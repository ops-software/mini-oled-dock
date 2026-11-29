//! Processor facts and speed: current and base clock (CallNtPowerInformation, ProcessorInformation), uptime
//! (GetTickCount64), cores, logical processors, sockets and caches (GetLogicalProcessorInformationEx) and whether
//! virtualisation is enabled in the firmware (IsProcessorFeaturePresent). Local queries only, no device and no rights.
use crate::le::{u16_at, u32_at, u64_at, u8_at};
use crate::SysmonError;

// PROCESSOR_POWER_INFORMATION.
pub const POWER_RECORD_LEN: usize = 24;
const O_MAX_MHZ: usize = 4;
const O_CURRENT_MHZ: usize = 8;
// SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX and the relationships inside it.
const O_RELATIONSHIP: usize = 0;
const O_SIZE: usize = 4;
const O_CORE_GROUP_COUNT: usize = 30;
const O_CORE_GROUP_MASK: usize = 32;
const GROUP_AFFINITY_LEN: usize = 16;
const O_CACHE_LEVEL: usize = 8;
const O_CACHE_SIZE: usize = 12;
const O_CACHE_TYPE: usize = 16;
const RELATION_PROCESSOR_CORE: u32 = 0;
const RELATION_CACHE: u32 = 2;
const RELATION_PROCESSOR_PACKAGE: u32 = 3;
const CACHE_TRACE: u32 = 3;
/// Topology answers above this size are not read.
pub const MAX_TOPOLOGY: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuSpeed {
    /// The mean current clock of the processors, MHz.
    pub current_mhz: u32,
    /// The highest rated clock of any processor, MHz.
    pub base_mhz: u32,
}

/// PROCESSOR_POWER_INFORMATION records: records with no rated clock (unfilled) are skipped; None when none is left.
pub fn parse_power(b: &[u8]) -> Option<CpuSpeed> {
    let (mut n, mut sum, mut base) = (0u64, 0u64, 0u32);
    for r in b.chunks_exact(POWER_RECORD_LEN) {
        let max = u32_at(r, O_MAX_MHZ)?;
        if max == 0 {
            continue;
        }
        n += 1;
        sum += u64::from(u32_at(r, O_CURRENT_MHZ)?);
        base = base.max(max);
    }
    (n > 0).then(|| CpuSpeed { current_mhz: ((sum + n / 2) / n) as u32, base_mhz: base })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Topology {
    pub cores: u32,
    pub logical: u32,
    pub sockets: u32,
    /// The total of every cache of that level (data and instruction for L1), bytes.
    pub l1_bytes: u64,
    pub l2_bytes: u64,
    pub l3_bytes: u64,
}

/// A GetLogicalProcessorInformationEx(RelationAll) answer: a damaged record (size too small or past the end) ends the
/// walk; None when no core was found.
pub fn parse_topology(b: &[u8]) -> Option<Topology> {
    let mut t = Topology::default();
    let mut at = 0usize;
    while let (Some(relationship), Some(size)) = (u32_at(b, at + O_RELATIONSHIP), u32_at(b, at + O_SIZE)) {
        let size = size as usize;
        let Some(rec) = b.get(at..at.saturating_add(size)).filter(|_| size >= 8) else { break };
        match relationship {
            RELATION_PROCESSOR_CORE => {
                t.cores += 1;
                let groups = u16_at(rec, O_CORE_GROUP_COUNT).unwrap_or(0) as usize;
                for g in 0..groups {
                    let Some(mask) = u64_at(rec, O_CORE_GROUP_MASK + g * GROUP_AFFINITY_LEN) else { break };
                    t.logical += mask.count_ones();
                }
            }
            RELATION_PROCESSOR_PACKAGE => t.sockets += 1,
            RELATION_CACHE if u32_at(rec, O_CACHE_TYPE).is_some_and(|k| k != CACHE_TRACE) => {
                let bytes = u64::from(u32_at(rec, O_CACHE_SIZE).unwrap_or(0));
                match u8_at(rec, O_CACHE_LEVEL) {
                    Some(1) => t.l1_bytes += bytes,
                    Some(2) => t.l2_bytes += bytes,
                    Some(3) => t.l3_bytes += bytes,
                    _ => {}
                }
            }
            _ => {}
        }
        at += size;
    }
    (t.cores > 0).then_some(t)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuArch {
    X64,
    Arm64,
    X86,
    Other(u16),
}

impl CpuArch {
    /// From SYSTEM_INFO.wProcessorArchitecture.
    pub fn from_code(code: u16) -> CpuArch {
        match code {
            9 => CpuArch::X64,
            12 => CpuArch::Arm64,
            0 => CpuArch::X86,
            other => CpuArch::Other(other),
        }
    }
}

/// What does not change while the system runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuFacts {
    pub arch: CpuArch,
    /// None when the topology could not be read.
    pub topology: Option<Topology>,
    /// Active logical processors in all groups.
    pub logical: u32,
    /// Virtualisation is enabled in the firmware.
    pub virtualization: bool,
}

/// One speed read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuReading {
    /// None when the power query fails.
    pub speed: Option<CpuSpeed>,
    /// Milliseconds since the system started.
    pub uptime_ms: u64,
}

/// The system calls behind the processor reader, so tests can play a recorded machine.
pub trait CpuOs {
    /// CallNtPowerInformation(ProcessorInformation) into out; Err(Status) with its NTSTATUS on failure.
    fn power(&mut self, out: &mut [u8]) -> Result<(), SysmonError>;
    /// Active logical processors in all groups.
    fn logical(&mut self) -> u32;
    /// GetTickCount64.
    fn tick_ms(&mut self) -> u64;
    /// GetLogicalProcessorInformationEx(RelationAll) into out.
    fn topology(&mut self, out: &mut Vec<u8>) -> Result<(), SysmonError>;
    /// IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED).
    fn virtualization(&mut self) -> bool;
    /// GetNativeSystemInfo's wProcessorArchitecture.
    fn arch(&mut self) -> u16;
}

/// The processor reader's state: the power buffer and the facts, read once.
pub struct CpuState<O: CpuOs = WinCpu> {
    os: O,
    power: Vec<u8>,
    facts: Option<CpuFacts>,
}

impl CpuState<WinCpu> {
    pub fn new() -> Self {
        Self::with_os(WinCpu)
    }
}

impl Default for CpuState<WinCpu> {
    fn default() -> Self {
        Self::new()
    }
}

impl<O: CpuOs> CpuState<O> {
    pub fn with_os(os: O) -> Self {
        CpuState { os, power: Vec::new(), facts: None }
    }

    /// The clock now and the uptime.
    pub fn read(&mut self) -> CpuReading {
        let records = self.os.logical().clamp(1, 4096) as usize;
        self.power.resize(records * POWER_RECORD_LEN, 0);
        self.power.fill(0);
        let speed = self.os.power(&mut self.power).ok().and_then(|()| parse_power(&self.power));
        CpuReading { speed, uptime_ms: self.os.tick_ms() }
    }

    /// The facts, read on the first call and kept.
    pub fn facts(&mut self) -> CpuFacts {
        if let Some(f) = self.facts {
            return f;
        }
        let mut buf = Vec::new();
        let topology = self.os.topology(&mut buf).ok().and_then(|()| parse_topology(&buf));
        let facts = CpuFacts {
            arch: CpuArch::from_code(self.os.arch()),
            topology,
            logical: self.os.logical(),
            virtualization: self.os.virtualization(),
        };
        self.facts = Some(facts);
        facts
    }
}

pub use win::WinCpu;

mod win {
    use super::{CpuOs, MAX_TOPOLOGY};
    use crate::le::win32_of;
    use crate::SysmonError;
    use windows::Win32::System::Power::{CallNtPowerInformation, ProcessorInformation};
    use windows::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, GetNativeSystemInfo, GetTickCount64, RelationAll, SYSTEM_INFO,
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX as SLPI_EX,
    };
    use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    /// The real system calls.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct WinCpu;

    impl CpuOs for WinCpu {
        fn power(&mut self, out: &mut [u8]) -> Result<(), SysmonError> {
            // SAFETY: out is writable for its length, which the call is given.
            let status = unsafe {
                CallNtPowerInformation(ProcessorInformation, None, 0, Some(out.as_mut_ptr().cast()), out.len() as u32)
            };
            if status.0 < 0 {
                return Err(SysmonError::Status(status.0));
            }
            Ok(())
        }

        fn logical(&mut self) -> u32 {
            crate::cpu::logical_cpus()
        }

        fn tick_ms(&mut self) -> u64 {
            // SAFETY: plain query.
            unsafe { GetTickCount64() }
        }

        fn topology(&mut self, out: &mut Vec<u8>) -> Result<(), SysmonError> {
            let mut len = 0u32;
            for _ in 0..3 {
                // u64 words keep the records aligned.
                let mut buf = vec![0u64; (len as usize).div_ceil(8)];
                let ptr = (!buf.is_empty()).then(|| buf.as_mut_ptr().cast::<SLPI_EX>());
                let mut got = (buf.len() * 8) as u32;
                // SAFETY: buf is writable and aligned for got bytes (or null with 0 to ask for the size).
                match unsafe { GetLogicalProcessorInformationEx(RelationAll, ptr, &mut got) } {
                    Ok(()) => {
                        let n = (got as usize).min(buf.len() * 8);
                        out.clear();
                        out.extend(buf.iter().flat_map(|w| w.to_le_bytes()).take(n));
                        return Ok(());
                    }
                    Err(e) if win32_of(&e) == ERROR_INSUFFICIENT_BUFFER && got as usize <= MAX_TOPOLOGY => len = got,
                    Err(e) => return Err(SysmonError::Win32(win32_of(&e))),
                }
            }
            Err(SysmonError::Win32(ERROR_INSUFFICIENT_BUFFER))
        }

        fn virtualization(&mut self) -> bool {
            // SAFETY: plain query.
            unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) }.as_bool()
        }

        fn arch(&mut self) -> u16 {
            let mut si = SYSTEM_INFO::default();
            // SAFETY: si is a local SYSTEM_INFO the call fills.
            unsafe { GetNativeSystemInfo(&mut si) };
            // SAFETY: the architecture member of the union is the one GetNativeSystemInfo fills.
            unsafe { si.Anonymous.Anonymous.wProcessorArchitecture.0 }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};
    use windows::Win32::System::Power::PROCESSOR_POWER_INFORMATION;
    use windows::Win32::System::SystemInformation as si;

    #[test]
    fn offsets_match_the_system_layouts() {
        assert_eq!(size_of::<PROCESSOR_POWER_INFORMATION>(), POWER_RECORD_LEN);
        assert_eq!(offset_of!(PROCESSOR_POWER_INFORMATION, MaxMhz), O_MAX_MHZ);
        assert_eq!(offset_of!(PROCESSOR_POWER_INFORMATION, CurrentMhz), O_CURRENT_MHZ);
        let union = offset_of!(si::SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);
        assert_eq!(offset_of!(si::SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Relationship), O_RELATIONSHIP);
        assert_eq!(offset_of!(si::SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size), O_SIZE);
        assert_eq!(union + offset_of!(si::PROCESSOR_RELATIONSHIP, GroupCount), O_CORE_GROUP_COUNT);
        assert_eq!(union + offset_of!(si::PROCESSOR_RELATIONSHIP, GroupMask), O_CORE_GROUP_MASK);
        assert_eq!(size_of::<si::GROUP_AFFINITY>(), GROUP_AFFINITY_LEN);
        assert_eq!(offset_of!(si::GROUP_AFFINITY, Mask), 0);
        assert_eq!(union + offset_of!(si::CACHE_RELATIONSHIP, Level), O_CACHE_LEVEL);
        assert_eq!(union + offset_of!(si::CACHE_RELATIONSHIP, CacheSize), O_CACHE_SIZE);
        assert_eq!(union + offset_of!(si::CACHE_RELATIONSHIP, Type), O_CACHE_TYPE);
    }

    #[test]
    fn codes_match_the_system() {
        assert_eq!(si::RelationProcessorCore.0 as u32, RELATION_PROCESSOR_CORE);
        assert_eq!(si::RelationCache.0 as u32, RELATION_CACHE);
        assert_eq!(si::RelationProcessorPackage.0 as u32, RELATION_PROCESSOR_PACKAGE);
        assert_eq!(si::CacheTrace.0 as u32, CACHE_TRACE);
        assert_eq!(CpuArch::from_code(si::PROCESSOR_ARCHITECTURE_AMD64.0), CpuArch::X64);
        assert_eq!(CpuArch::from_code(si::PROCESSOR_ARCHITECTURE_ARM64.0), CpuArch::Arm64);
        assert_eq!(CpuArch::from_code(si::PROCESSOR_ARCHITECTURE_INTEL.0), CpuArch::X86);
        assert_eq!(CpuArch::from_code(5), CpuArch::Other(5));
    }

    #[test]
    fn a_damaged_topology_ends_the_walk() {
        let mut rec = vec![0u8; 48];
        rec[O_SIZE..O_SIZE + 4].copy_from_slice(&48u32.to_le_bytes());
        rec[O_CORE_GROUP_COUNT] = 1;
        rec[O_CORE_GROUP_MASK] = 0b11;
        let mut b = rec.clone();
        b.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(parse_topology(&b).map(|t| (t.cores, t.logical)), Some((1, 2)), "a size-0 record stops the walk");
        let mut past = rec.clone();
        past[O_SIZE..O_SIZE + 4].copy_from_slice(&4096u32.to_le_bytes());
        assert_eq!(parse_topology(&past), None, "a record past the end is not read");
        let mut groups = rec;
        groups[O_CORE_GROUP_COUNT..O_CORE_GROUP_COUNT + 2].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(parse_topology(&groups).map(|t| t.logical), Some(2), "a group count past the record is bounded");
        assert_eq!(parse_topology(&[]), None);
    }
}
