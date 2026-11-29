//! The set of readings a view needs.
use crate::model::view::{ColumnId, Page, ViewMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Need {
    Procs,
    Windows,
    Hung,
    PerCore,
    MemLists,
    Disks,
    Nics,
    GpuTotal,
    GpuPerProc,
    Services,
    /// Processor speed and facts, uptime (the system thread).
    CpuFacts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NeedSet(pub u16);

impl NeedSet {
    pub const EMPTY: NeedSet = NeedSet(0);
    pub const fn with(self, n: Need) -> NeedSet {
        NeedSet(self.0 | (1 << n as u8))
    }
    pub const fn has(self, n: Need) -> bool {
        self.0 & (1 << n as u8) != 0
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Strip {
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

/// A small set of strip cells, so the window's inputs stay Copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StripCells(u8);

impl StripCells {
    pub const NONE: StripCells = StripCells(0);
    pub const ALL: [Strip; 5] = [Strip::Cpu, Strip::Memory, Strip::Disk, Strip::Network, Strip::Gpu];
    const fn bit(s: Strip) -> u8 {
        1 << s as u8
    }
    pub const fn with(self, s: Strip) -> StripCells {
        StripCells(self.0 | Self::bit(s))
    }
    pub const fn has(self, s: Strip) -> bool {
        self.0 & Self::bit(s) != 0
    }
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    /// The cells in the order of Strip, into `buf`; returns how many.
    pub fn fill(self, buf: &mut [Strip; 5]) -> usize {
        let mut n = 0;
        for s in Self::ALL {
            if self.has(s) {
                buf[n] = s;
                n += 1;
            }
        }
        n
    }
}

pub struct ViewNeeds<'a> {
    pub page: Page,
    pub mode: ViewMode,
    pub columns: &'a [ColumnId],
    pub strips: &'a [Strip],
    pub expanded: &'a [Strip],
    pub windows_rows_visible: bool,
    pub verdict_on: bool,
}
// No pane_open: no sampler depends on the details pane (its facts are lazy per-row queries in P3); a later need adds the
// field and its need_set rule in one freeze-change PR.

pub fn need_set(v: &ViewNeeds) -> NeedSet {
    let processes = v.page == Page::Processes;
    let performance = v.page == Page::Performance;
    let grouped = processes && v.mode == ViewMode::Grouped;
    let has_col = |c: ColumnId| v.columns.contains(&c);
    let has_strip = |s: Strip| v.strips.contains(&s);
    let mut set = NeedSet::EMPTY;
    if v.page != Page::Startup || v.verdict_on {
        set = set.with(Need::Procs);
    }
    // The strip's verdict reads the hung apps: any shown strip on Processes brings them, whatever the view.
    let strip_on = processes && !v.strips.is_empty();
    let windows = grouped || v.verdict_on || strip_on;
    let hung = windows || has_col(ColumnId::Status);
    if hung {
        // Hung always brings Windows: the hung check walks the window list.
        set = set.with(Need::Windows).with(Need::Hung);
    }
    if windows {
        set = set.with(Need::Windows);
    }
    if grouped || v.verdict_on || (performance && has_strip(Strip::Cpu)) {
        set = set.with(Need::PerCore);
    }
    if performance && v.expanded.contains(&Strip::Memory) {
        set = set.with(Need::MemLists);
    }
    // The strip's Disco and Rete cells show on Processes; the Performance list shows every disk and adapter.
    let strip_shown = processes || performance;
    if strip_shown && has_strip(Strip::Disk) {
        set = set.with(Need::Disks);
    }
    if strip_shown && has_strip(Strip::Network) {
        set = set.with(Need::Nics);
    }
    if strip_shown && has_strip(Strip::Cpu) {
        set = set.with(Need::CpuFacts);
    }
    if performance && has_strip(Strip::Gpu) {
        set = set.with(Need::GpuTotal);
    }
    if has_col(ColumnId::Gpu) || has_col(ColumnId::GpuEngine) || has_col(ColumnId::GpuMemory) {
        set = set.with(Need::GpuPerProc);
    }
    if v.page == Page::Services || (processes && v.windows_rows_visible) {
        set = set.with(Need::Services);
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Need; 11] = [
        Need::Procs,
        Need::Windows,
        Need::Hung,
        Need::PerCore,
        Need::MemLists,
        Need::Disks,
        Need::Nics,
        Need::GpuTotal,
        Need::GpuPerProc,
        Need::Services,
        Need::CpuFacts,
    ];

    fn set_of(list: &[Need]) -> NeedSet {
        list.iter().fold(NeedSet::EMPTY, |s, n| s.with(*n))
    }

    fn base<'a>() -> ViewNeeds<'a> {
        ViewNeeds {
            page: Page::Processes,
            mode: ViewMode::Grouped,
            columns: &[ColumnId::Name, ColumnId::Cpu, ColumnId::Memory],
            strips: &[],
            expanded: &[],
            windows_rows_visible: true,
            verdict_on: false,
        }
    }

    #[test]
    fn a_shown_strip_brings_the_hung_check_in_every_view() {
        for mode in [ViewMode::Grouped, ViewMode::Tree, ViewMode::List] {
            let on = need_set(&ViewNeeds { mode, windows_rows_visible: false, strips: &[Strip::Memory], ..base() });
            assert!(on.has(Need::Windows) && on.has(Need::Hung), "{mode:?}");
            let off = need_set(&ViewNeeds { mode, windows_rows_visible: false, strips: &[], ..base() });
            assert_eq!(off.has(Need::Hung), mode == ViewMode::Grouped, "{mode:?}");
        }
        // Another page has no strip and no verdict.
        let other =
            need_set(&ViewNeeds { page: Page::Services, mode: ViewMode::List, strips: &[Strip::Memory], ..base() });
        assert!(!other.has(Need::Hung));
    }

    #[test]
    fn need_set_table() {
        use Need::*;
        let cases: Vec<(&str, ViewNeeds, Vec<Need>)> = vec![
            ("default", base(), vec![Procs, Windows, Hung, PerCore, Services]),
            (
                "windows section collapsed",
                ViewNeeds { windows_rows_visible: false, ..base() },
                vec![Procs, Windows, Hung, PerCore],
            ),
            ("tree needs no windows", ViewNeeds { mode: ViewMode::Tree, ..base() }, vec![Procs, Services]),
            ("list needs no windows", ViewNeeds { mode: ViewMode::List, ..base() }, vec![Procs, Services]),
            (
                "tree with the verdict",
                ViewNeeds { mode: ViewMode::Tree, verdict_on: true, ..base() },
                vec![Procs, Windows, Hung, PerCore, Services],
            ),
            (
                "status column alone brings hung and windows",
                ViewNeeds { mode: ViewMode::List, columns: &[ColumnId::Status], windows_rows_visible: false, ..base() },
                vec![Procs, Windows, Hung],
            ),
            (
                "gpu column",
                ViewNeeds { mode: ViewMode::List, columns: &[ColumnId::Gpu], windows_rows_visible: false, ..base() },
                vec![Procs, GpuPerProc],
            ),
            (
                "gpu columns",
                ViewNeeds {
                    mode: ViewMode::List,
                    columns: &[ColumnId::GpuEngine],
                    windows_rows_visible: false,
                    ..base()
                },
                vec![Procs, GpuPerProc],
            ),
            (
                "gpu memory column",
                ViewNeeds {
                    mode: ViewMode::List,
                    columns: &[ColumnId::GpuMemory],
                    windows_rows_visible: false,
                    ..base()
                },
                vec![Procs, GpuPerProc],
            ),
            (
                "performance cpu strip",
                ViewNeeds { page: Page::Performance, strips: &[Strip::Cpu], ..base() },
                vec![Procs, PerCore, CpuFacts],
            ),
            (
                "performance every strip, memory expanded",
                ViewNeeds {
                    page: Page::Performance,
                    strips: &[Strip::Cpu, Strip::Memory, Strip::Disk, Strip::Network, Strip::Gpu],
                    expanded: &[Strip::Memory],
                    ..base()
                },
                vec![Procs, PerCore, MemLists, Disks, Nics, GpuTotal, CpuFacts],
            ),
            (
                "performance memory strip not expanded",
                ViewNeeds { page: Page::Performance, strips: &[Strip::Memory], ..base() },
                vec![Procs],
            ),
            (
                "performance with the verdict",
                ViewNeeds { page: Page::Performance, verdict_on: true, ..base() },
                vec![Procs, Windows, Hung, PerCore],
            ),
            ("services page", ViewNeeds { page: Page::Services, ..base() }, vec![Procs, Services]),
            (
                "processes strip: disk cell",
                ViewNeeds { strips: &[Strip::Disk], ..base() },
                vec![Procs, Windows, Hung, PerCore, Services, Disks],
            ),
            (
                "processes strip: network cell",
                ViewNeeds { strips: &[Strip::Network], ..base() },
                vec![Procs, Windows, Hung, PerCore, Services, Nics],
            ),
            (
                "processes strip: cpu cell brings the facts and the hung check, not the cores",
                ViewNeeds { mode: ViewMode::List, windows_rows_visible: false, strips: &[Strip::Cpu], ..base() },
                vec![Procs, Windows, Hung, CpuFacts],
            ),
            (
                "processes strip: memory cell brings nothing more",
                ViewNeeds { strips: &[Strip::Memory], ..base() },
                vec![Procs, Windows, Hung, PerCore, Services],
            ),
            (
                "processes strip: all four cells",
                ViewNeeds { strips: &[Strip::Cpu, Strip::Memory, Strip::Disk, Strip::Network], ..base() },
                vec![Procs, Windows, Hung, PerCore, Services, Disks, Nics, CpuFacts],
            ),
            (
                "performance disk only",
                ViewNeeds { page: Page::Performance, strips: &[Strip::Disk], ..base() },
                vec![Procs, Disks],
            ),
            (
                "performance network only",
                ViewNeeds { page: Page::Performance, strips: &[Strip::Network], ..base() },
                vec![Procs, Nics],
            ),
            (
                "strips on the other pages are ignored",
                ViewNeeds { page: Page::Services, strips: &[Strip::Disk, Strip::Network, Strip::Cpu], ..base() },
                vec![Procs, Services],
            ),
            (
                "gpu cell only counts on performance",
                ViewNeeds { strips: &[Strip::Gpu], ..base() },
                vec![Procs, Windows, Hung, PerCore, Services],
            ),
            (
                "details page ignores the strip",
                ViewNeeds { page: Page::Details, strips: &[Strip::Disk, Strip::Cpu], ..base() },
                vec![Procs],
            ),
        ];
        for (name, view, want) in cases {
            assert_eq!(need_set(&view), set_of(&want), "{name}");
        }
    }

    #[test]
    fn startup_page_needs_nothing_in_step_a() {
        let v = ViewNeeds { page: Page::Startup, windows_rows_visible: false, ..base() };
        let v = ViewNeeds { mode: ViewMode::List, ..v };
        assert!(need_set(&v).is_empty());
        let on = ViewNeeds { verdict_on: true, ..v };
        assert!(need_set(&on).has(Need::Procs));
    }

    #[test]
    fn strip_cells_are_a_set() {
        let none = StripCells::default();
        assert!(none.is_empty() && none == StripCells::NONE);
        let c = StripCells::NONE.with(Strip::Network).with(Strip::Cpu);
        assert!(c.has(Strip::Cpu) && c.has(Strip::Network) && !c.has(Strip::Disk) && !c.is_empty());
        let mut buf = [Strip::Gpu; 5];
        let n = c.fill(&mut buf);
        assert_eq!(&buf[..n], &[Strip::Cpu, Strip::Network]);
        assert_eq!(c.with(Strip::Cpu), c);
        let all = StripCells::ALL.iter().fold(none, |s, x| s.with(*x));
        assert_eq!(all.fill(&mut buf), 5);
    }

    #[test]
    fn set_bits_are_distinct() {
        let mut seen = NeedSet::EMPTY;
        for n in ALL {
            assert!(!seen.has(n));
            seen = seen.with(n);
        }
    }
}
