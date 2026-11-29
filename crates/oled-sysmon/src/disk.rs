//! Physical disks: active time and throughput from IOCTL_DISK_PERFORMANCE, SSD or HDD from the seek penalty, the model
//! and the capacity when the system gives them without admin rights, and the drive letters on each disk.
//!
//! Pull-based: the caller keeps a [`DiskState`] and calls [`DiskState::read`] once per update; each read gives the rates
//! since the previous one (none on the first). Every device call is bounded: handles are opened with desired access 0
//! (no rights asked, no elevation) and FILE_FLAG_OVERLAPPED, each IOCTL is waited for at most [`IOCTL_WAIT_MS`] and
//! cancelled past it. A disk that fails or times out is reported unavailable and tried again at most once per
//! [`RETRY_MS`]; nothing here retries in a loop, logs or asks the person for anything.
use crate::le::{count_at, u32_at, u8_at};
use crate::SysmonError;

/// The longest wait for one IOCTL before it is cancelled.
pub const IOCTL_WAIT_MS: u32 = 250;
/// After a cancel, the longest wait for the system to settle the operation; past it the operation is parked (its
/// handle and buffers kept) until the system completes it.
pub const CANCEL_WAIT_MS: u32 = 50;
/// A disk that failed or timed out is tried again after this long, never sooner.
pub const RETRY_MS: u64 = 60_000;
/// The disks, their type, model, capacity and volumes are read again this often.
pub const LAYOUT_MS: u64 = 60_000;
/// Disk numbers probed: \\.\PhysicalDrive0 to \\.\PhysicalDrive31.
pub const MAX_DISKS: u32 = 32;
/// A read more than this long after the previous one gives no rates and starts again, so a figure never averages
/// over a pause (a hidden window, a sleep).
pub const MAX_GAP_MS: u64 = 30_000;
/// Operations still in flight after their cancel; while this many are parked no new IOCTL is issued.
pub const MAX_PARKED: usize = 4;

pub const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020;
pub const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;
pub const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
pub const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
/// STORAGE_PROPERTY_ID values for IOCTL_STORAGE_QUERY_PROPERTY.
pub const STORAGE_DEVICE_PROPERTY: u32 = 0;
pub const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;

/// The code a call past its deadline gives.
pub const ERROR_TIMEOUT: u32 = 1460;
/// The code of an IOCTL refused because [`MAX_PARKED`] operations are still in flight.
pub const ERROR_BUSY: u32 = 170;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_NO_SUCH_DEVICE: u32 = 433;
const ERROR_DEVICE_NOT_CONNECTED: u32 = 1167;

// DISK_PERFORMANCE.
pub const PERFORMANCE_LEN: usize = 88;
const O_BYTES_READ: usize = 0;
const O_BYTES_WRITTEN: usize = 8;
const O_IDLE_TIME: usize = 32;
const O_QUERY_TIME: usize = 56;
// STORAGE_DEVICE_DESCRIPTOR (the serial number is never read).
const O_REMOVABLE: usize = 10;
const O_VENDOR: usize = 12;
const O_PRODUCT: usize = 16;
const DESCRIPTOR_BUF: usize = 1024;
// DEVICE_SEEK_PENALTY_DESCRIPTOR.
const O_SEEK_SIZE: usize = 4;
const O_INCURS_SEEK_PENALTY: usize = 8;
const SEEK_PENALTY_LEN: usize = 12;
// DISK_GEOMETRY_EX.
const O_DISK_SIZE: usize = 24;
const GEOMETRY_BUF: usize = 256;
// VOLUME_DISK_EXTENTS and DISK_EXTENT.
const O_EXTENT_COUNT: usize = 0;
const O_FIRST_EXTENT: usize = 8;
const EXTENT_LEN: usize = 24;
const EXTENTS_BUF: usize = O_FIRST_EXTENT + 16 * EXTENT_LEN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskKind {
    Ssd,
    Hdd,
    /// The disk does not answer the seek-penalty query.
    Unknown,
}

/// The counters of one IOCTL_DISK_PERFORMANCE answer. Idle and query times share one clock (100 ns units).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PerfCounters {
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub idle: u64,
    pub query: u64,
}

/// What changed between two reads of one disk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiskRates {
    /// 0.0..=100.0: the share of the interval the disk was not idle.
    pub active_percent: f32,
    pub read_bytes_per_s: f64,
    pub write_bytes_per_s: f64,
}

/// Model and removability from STORAGE_DEVICE_DESCRIPTOR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub model: Option<String>,
    pub removable: bool,
}

/// One physical disk as a read reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    /// N of \\.\PhysicalDriveN, the "Disk N" of the page.
    pub number: u32,
    /// False after a failed or timed-out call, until a retry succeeds (at most once per RETRY_MS).
    pub available: bool,
    pub kind: DiskKind,
    pub model: Option<String>,
    pub capacity_bytes: Option<u64>,
    pub removable: bool,
    /// Drive letters with a volume on this disk, in order.
    pub volumes: Vec<char>,
    /// None on the first read after a disk appears or recovers, after a counter reset and while unavailable.
    pub rates: Option<DiskRates>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskReport {
    /// In disk-number order.
    pub disks: Vec<Disk>,
}

impl DiskReport {
    /// The highest active time of any disk with rates.
    pub fn busiest_percent(&self) -> Option<f32> {
        self.disks.iter().filter_map(|d| d.rates).map(|r| r.active_percent).reduce(f32::max)
    }

    /// Read plus write of every disk with rates.
    pub fn total_bytes_per_s(&self) -> Option<f64> {
        self.disks.iter().filter_map(|d| d.rates).map(|r| r.read_bytes_per_s + r.write_bytes_per_s).reduce(|a, b| a + b)
    }
}

/// The system calls behind the disk reader, so tests can play a recorded or failing machine.
pub trait DiskOs {
    type Handle;
    /// Opens \\.\PhysicalDrive{number} with desired access 0, sharing read and write, FILE_FLAG_OVERLAPPED.
    fn open_disk(&mut self, number: u32) -> Result<Self::Handle, SysmonError>;
    /// Opens \\.\{letter}: the same way.
    fn open_volume(&mut self, letter: u8) -> Result<Self::Handle, SysmonError>;
    /// One IOCTL: Ok(bytes written to out), or Win32(ERROR_TIMEOUT) when it did not finish within IOCTL_WAIT_MS (it
    /// is then cancelled).
    fn control(
        &mut self,
        handle: &mut Self::Handle,
        code: u32,
        input: &[u8],
        out: &mut [u8],
    ) -> Result<usize, SysmonError>;
    /// Drive letters (bit 0 = A) whose device is a disk volume; network, optical and substituted letters are left out.
    fn volume_letters(&mut self) -> u32;
    /// A monotonic clock in milliseconds.
    fn now_ms(&mut self) -> u64;
}

/// DISK_PERFORMANCE: None when it is short or a counter is negative.
pub fn parse_performance(b: &[u8]) -> Option<PerfCounters> {
    Some(PerfCounters {
        bytes_read: count_at(b, O_BYTES_READ)?,
        bytes_written: count_at(b, O_BYTES_WRITTEN)?,
        idle: count_at(b, O_IDLE_TIME)?,
        query: count_at(b, O_QUERY_TIME)?,
    })
}

/// The rates between two answers of one disk, `elapsed_ms` apart on the reader's clock; None when no time passed or
/// more than MAX_GAP_MS, when the query clock did not move, or when a counter went back (a reset: the next read starts
/// again from the new values).
pub fn rates(prev: &PerfCounters, now: &PerfCounters, elapsed_ms: u64) -> Option<DiskRates> {
    let d_query = now.query.checked_sub(prev.query).filter(|d| *d > 0)?;
    let d_idle = now.idle.checked_sub(prev.idle)?;
    let d_read = now.bytes_read.checked_sub(prev.bytes_read)?;
    let d_write = now.bytes_written.checked_sub(prev.bytes_written)?;
    if elapsed_ms == 0 || elapsed_ms > MAX_GAP_MS {
        return None;
    }
    let secs = elapsed_ms as f64 / 1000.0;
    let active = (100.0 - d_idle as f64 * 100.0 / d_query as f64).clamp(0.0, 100.0) as f32;
    Some(DiskRates {
        active_percent: active,
        read_bytes_per_s: d_read as f64 / secs,
        write_bytes_per_s: d_write as f64 / secs,
    })
}

/// STORAGE_DEVICE_DESCRIPTOR: the model is the vendor and product strings (a bus name standing as the vendor is
/// dropped), printable ASCII with the spaces collapsed.
pub fn parse_device_descriptor(b: &[u8]) -> Option<Identity> {
    let removable = u8_at(b, O_REMOVABLE)? != 0;
    let vendor =
        ascii_at(b, u32_at(b, O_VENDOR)?).filter(|v| !v.eq_ignore_ascii_case("ATA") && !v.eq_ignore_ascii_case("NVMe"));
    let product = ascii_at(b, u32_at(b, O_PRODUCT)?);
    let model = match (vendor, product) {
        (Some(v), Some(p)) if !p.to_ascii_lowercase().starts_with(&v.to_ascii_lowercase()) => Some(format!("{v} {p}")),
        (_, Some(p)) => Some(p),
        (v, None) => v,
    };
    Some(Identity { model, removable })
}

fn ascii_at(b: &[u8], offset: u32) -> Option<String> {
    let at = usize::try_from(offset).ok().filter(|a| *a != 0)?;
    let tail = b.get(at..)?;
    let end = tail.iter().position(|c| *c == 0).unwrap_or(tail.len());
    let text: String = tail[..end].iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { ' ' }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// DEVICE_SEEK_PENALTY_DESCRIPTOR: a seek penalty means a spinning disk.
pub fn parse_seek_penalty(b: &[u8]) -> Option<DiskKind> {
    let size = u32_at(b, O_SEEK_SIZE)? as usize;
    if size <= O_INCURS_SEEK_PENALTY {
        return None;
    }
    Some(if u8_at(b, O_INCURS_SEEK_PENALTY)? != 0 { DiskKind::Hdd } else { DiskKind::Ssd })
}

/// DISK_GEOMETRY_EX: the disk size in bytes.
pub fn parse_geometry_size(b: &[u8]) -> Option<u64> {
    count_at(b, O_DISK_SIZE).filter(|s| *s > 0)
}

/// VOLUME_DISK_EXTENTS: the disk numbers the volume lies on, each once, as far as the bytes go.
pub fn parse_extents(b: &[u8]) -> Vec<u32> {
    let count = u32_at(b, O_EXTENT_COUNT).unwrap_or(0) as usize;
    let mut disks = Vec::new();
    for i in 0..count {
        let Some(disk) = u32_at(b, O_FIRST_EXTENT + i * EXTENT_LEN) else { break };
        if !disks.contains(&disk) {
            disks.push(disk);
        }
    }
    disks
}

/// STORAGE_PROPERTY_QUERY for one property, PropertyStandardQuery.
pub fn property_query(property: u32) -> [u8; 12] {
    let mut q = [0u8; 12];
    q[..4].copy_from_slice(&property.to_le_bytes());
    q
}

/// The device is gone (removed, or never there): the disk leaves the list until a later scan finds it.
fn is_gone(e: SysmonError) -> bool {
    matches!(
        e,
        SysmonError::Win32(
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_NO_SUCH_DEVICE | ERROR_DEVICE_NOT_CONNECTED
        )
    )
}

/// The device did not answer in time (or calls are refused while some are parked): the disk is marked unavailable.
fn is_stall(e: SysmonError) -> bool {
    matches!(e, SysmonError::Win32(ERROR_TIMEOUT | ERROR_BUSY))
}

#[derive(Clone, Debug)]
struct Slot {
    number: u32,
    kind: DiskKind,
    model: Option<String>,
    capacity: Option<u64>,
    removable: bool,
    volumes: Vec<char>,
    /// The descriptor, seek penalty and geometry were asked since the disk appeared or last failed.
    layout: bool,
    prev: Option<(PerfCounters, u64)>,
    rates: Option<DiskRates>,
    /// Unavailable until this time.
    retry_at: Option<u64>,
}

impl Slot {
    fn new(number: u32) -> Slot {
        Slot {
            number,
            kind: DiskKind::Unknown,
            model: None,
            capacity: None,
            removable: false,
            volumes: Vec::new(),
            layout: false,
            prev: None,
            rates: None,
            retry_at: None,
        }
    }

    fn waiting(&self, now: u64) -> bool {
        self.retry_at.is_some_and(|t| now < t)
    }

    fn fail(&mut self, now: u64) {
        self.prev = None;
        self.rates = None;
        self.retry_at = Some(now.saturating_add(RETRY_MS));
    }

    fn report(&self) -> Disk {
        Disk {
            number: self.number,
            available: self.retry_at.is_none(),
            kind: self.kind,
            model: self.model.clone(),
            capacity_bytes: self.capacity,
            removable: self.removable,
            volumes: self.volumes.clone(),
            rates: self.rates,
        }
    }
}

/// Descriptor, seek penalty and geometry of an open disk. A field the disk does not give stays unknown; a stall stops
/// at once (no further IOCTL to that disk) and is returned.
fn read_layout<O: DiskOs>(os: &mut O, h: &mut O::Handle, slot: &mut Slot) -> Result<(), SysmonError> {
    let mut out = [0u8; DESCRIPTOR_BUF];
    match os.control(h, IOCTL_STORAGE_QUERY_PROPERTY, &property_query(STORAGE_DEVICE_PROPERTY), &mut out) {
        Ok(n) => {
            if let Some(id) = parse_device_descriptor(&out[..n.min(out.len())]) {
                slot.model = id.model;
                slot.removable = id.removable;
            }
        }
        Err(e) if is_stall(e) || is_gone(e) => return Err(e),
        Err(_) => {}
    }
    let mut out = [0u8; SEEK_PENALTY_LEN];
    let query = property_query(STORAGE_DEVICE_SEEK_PENALTY_PROPERTY);
    slot.kind = match os.control(h, IOCTL_STORAGE_QUERY_PROPERTY, &query, &mut out) {
        Ok(n) => parse_seek_penalty(&out[..n.min(out.len())]).unwrap_or(DiskKind::Unknown),
        Err(e) if is_stall(e) || is_gone(e) => return Err(e),
        Err(_) => DiskKind::Unknown,
    };
    let mut out = [0u8; GEOMETRY_BUF];
    slot.capacity = match os.control(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut out) {
        Ok(n) => parse_geometry_size(&out[..n.min(out.len())]),
        Err(e) if is_stall(e) || is_gone(e) => return Err(e),
        Err(_) => None,
    };
    slot.layout = true;
    Ok(())
}

/// One performance answer, with the layout first when it is not known yet.
fn sample<O: DiskOs>(os: &mut O, slot: &mut Slot) -> Result<PerfCounters, SysmonError> {
    let mut h = os.open_disk(slot.number)?;
    if !slot.layout {
        read_layout(os, &mut h, slot)?;
    }
    let mut out = [0u8; PERFORMANCE_LEN];
    let n = os.control(&mut h, IOCTL_DISK_PERFORMANCE, &[], &mut out)?;
    parse_performance(&out[..n.min(out.len())])
        .ok_or(SysmonError::Layout { offset: n as u32, what: "disk performance" })
}

/// The disk reader's state: the disks found, their last counters and their retry times.
pub struct DiskState<O: DiskOs = WinDisks> {
    os: O,
    slots: Vec<Slot>,
    next_layout: Option<u64>,
}

impl DiskState<WinDisks> {
    pub fn new() -> Self {
        Self::with_os(WinDisks::new())
    }
}

impl Default for DiskState<WinDisks> {
    fn default() -> Self {
        Self::new()
    }
}

impl<O: DiskOs> DiskState<O> {
    pub fn with_os(os: O) -> Self {
        DiskState { os, slots: Vec::new(), next_layout: None }
    }

    /// One read of every disk: the layout scan when it is due (the first read and then once per LAYOUT_MS), then one
    /// performance IOCTL per available disk.
    pub fn read(&mut self) -> DiskReport {
        let now = self.os.now_ms();
        if self.next_layout.is_none_or(|t| now >= t) {
            self.scan(now);
            self.next_layout = Some(now.saturating_add(LAYOUT_MS));
        }
        let Self { os, slots, .. } = self;
        slots.retain_mut(|slot| {
            if slot.waiting(now) {
                return true;
            }
            slot.retry_at = None;
            match sample(os, slot) {
                Ok(c) => {
                    slot.rates = slot.prev.and_then(|(p, at)| rates(&p, &c, now.saturating_sub(at)));
                    slot.prev = Some((c, now));
                    true
                }
                Err(e) if is_gone(e) => false,
                Err(_) => {
                    slot.fail(now);
                    true
                }
            }
        });
        DiskReport { disks: self.slots.iter().map(Slot::report).collect() }
    }

    /// Finds the disks (each number opened once; a disk waiting for its retry is not touched), reads their layout and
    /// maps the drive letters onto them.
    fn scan(&mut self, now: u64) {
        let Self { os, slots, .. } = self;
        for number in 0..MAX_DISKS {
            let pos = slots.iter().position(|s| s.number == number);
            if pos.is_some_and(|p| slots[p].waiting(now)) {
                continue;
            }
            let opened = os.open_disk(number);
            if matches!(opened, Err(e) if is_gone(e)) {
                if let Some(p) = pos {
                    slots.remove(p);
                }
                continue;
            }
            let p = pos.unwrap_or_else(|| {
                slots.push(Slot::new(number));
                slots.len() - 1
            });
            let slot = &mut slots[p];
            slot.retry_at = None;
            let laid = opened.and_then(|mut h| read_layout(os, &mut h, slot));
            if laid.is_err() {
                slot.layout = false;
                slot.fail(now);
            }
        }
        slots.sort_by_key(|s| s.number);
        for slot in slots.iter_mut() {
            slot.volumes.clear();
        }
        let letters = os.volume_letters();
        for bit in 0..26u8 {
            if letters & (1 << bit) == 0 {
                continue;
            }
            let letter = b'A' + bit;
            let Ok(mut h) = os.open_volume(letter) else { continue };
            let mut out = [0u8; EXTENTS_BUF];
            let Ok(n) = os.control(&mut h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut out) else { continue };
            for disk in parse_extents(&out[..n.min(out.len())]) {
                if let Some(slot) = slots.iter_mut().find(|s| s.number == disk) {
                    slot.volumes.push(char::from(letter));
                }
            }
        }
    }
}

pub use win::{DeviceHandle, WinDisks};

mod win {
    use super::{DiskOs, CANCEL_WAIT_MS, ERROR_BUSY, ERROR_TIMEOUT, IOCTL_WAIT_MS, MAX_PARKED};
    use crate::le::win32_of;
    use crate::SysmonError;
    use std::time::{Duration, Instant};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetLogicalDrives, QueryDosDeviceW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Threading::CreateEventW;
    use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResultEx, OVERLAPPED};

    const ERROR_IO_PENDING: u32 = 997;
    const ERROR_IO_INCOMPLETE: u32 = 996;
    const WAIT_TIMEOUT: u32 = 258;
    const ERROR_INVALID_HANDLE: u32 = 6;

    fn err(e: &windows::core::Error) -> SysmonError {
        SysmonError::Win32(win32_of(e))
    }

    fn still_pending(e: &windows::core::Error) -> bool {
        matches!(win32_of(e), WAIT_TIMEOUT | ERROR_IO_INCOMPLETE)
    }

    fn live(h: HANDLE) -> bool {
        !h.0.is_null() && h.0 as isize != -1
    }

    fn close(h: HANDLE) {
        if live(h) {
            // SAFETY: h is a handle this module opened and owns; it is closed once.
            let _ = unsafe { CloseHandle(h) };
        }
    }

    /// A device handle opened with access 0 and FILE_FLAG_OVERLAPPED; closed on drop.
    pub struct DeviceHandle(HANDLE);

    // SAFETY: a kernel handle is valid on any thread of the process; nothing here is thread-affine.
    unsafe impl Send for DeviceHandle {}

    impl Drop for DeviceHandle {
        fn drop(&mut self) {
            close(self.0);
        }
    }

    /// One IOCTL's OVERLAPPED and buffers, boxed so the system can write to them until the operation completes.
    struct Op {
        ov: OVERLAPPED,
        input: Vec<u8>,
        output: Vec<u8>,
        file: HANDLE,
        event: HANDLE,
    }

    /// The real system calls. Operations that outlive their cancel are parked here, with their handle and buffers,
    /// until the system completes them; at most MAX_PARKED, and a drop with some still in flight leaks them rather
    /// than free memory the system may still write.
    pub struct WinDisks {
        start: Instant,
        // Boxed: a parked op's OVERLAPPED and buffers must keep their address while the Vec grows or shrinks.
        #[allow(clippy::vec_box)]
        parked: Vec<Box<Op>>,
    }

    // SAFETY: the handles and the parked OVERLAPPED blocks belong to the process, not to a thread; CancelIoEx and
    // GetOverlappedResultEx work from any thread.
    unsafe impl Send for WinDisks {}

    impl WinDisks {
        pub fn new() -> WinDisks {
            WinDisks { start: Instant::now(), parked: Vec::new() }
        }

        /// Operations still in flight after their cancel.
        pub fn parked(&self) -> usize {
            self.parked.len()
        }

        fn reap(&mut self) {
            self.parked.retain_mut(|op| {
                let mut n = 0u32;
                // SAFETY: the op's own handle and OVERLAPPED, alive in its box; a zero wait only polls.
                let r = unsafe { GetOverlappedResultEx(op.file, &op.ov, &mut n, 0, false) };
                if matches!(&r, Err(e) if still_pending(e)) {
                    return true;
                }
                close(op.event);
                close(op.file);
                false
            });
        }
    }

    impl Default for WinDisks {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for WinDisks {
        fn drop(&mut self) {
            self.reap();
            for op in self.parked.drain(..) {
                // The system may still complete these and write into them: leak, never free.
                std::mem::forget(op);
            }
        }
    }

    /// Opens a device with access 0. An open is a synchronous create the system answers without media I/O; one that
    /// still takes longer than IOCTL_WAIT_MS counts as a stall, so the disk is left alone until its retry.
    fn open(path: &str) -> Result<DeviceHandle, SysmonError> {
        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let started = Instant::now();
        // SAFETY: wide is NUL-terminated and outlives the call; access 0 asks for no rights on the device.
        let h = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map_err(|e| err(&e))?;
        let handle = DeviceHandle(h);
        if started.elapsed() > Duration::from_millis(u64::from(IOCTL_WAIT_MS)) {
            return Err(SysmonError::Win32(ERROR_TIMEOUT));
        }
        Ok(handle)
    }

    /// The first string of a QueryDosDeviceW answer names a disk volume.
    pub(super) fn is_disk_volume(target: &[u16]) -> bool {
        let end = target.iter().position(|u| *u == 0).unwrap_or(target.len());
        String::from_utf16_lossy(&target[..end]).starts_with(r"\Device\HarddiskVolume")
    }

    impl DiskOs for WinDisks {
        type Handle = DeviceHandle;

        fn open_disk(&mut self, number: u32) -> Result<DeviceHandle, SysmonError> {
            open(&format!(r"\\.\PhysicalDrive{number}"))
        }

        fn open_volume(&mut self, letter: u8) -> Result<DeviceHandle, SysmonError> {
            open(&format!(r"\\.\{}:", char::from(letter)))
        }

        fn control(
            &mut self,
            handle: &mut DeviceHandle,
            code: u32,
            input: &[u8],
            out: &mut [u8],
        ) -> Result<usize, SysmonError> {
            self.reap();
            if self.parked.len() >= MAX_PARKED {
                return Err(SysmonError::Win32(ERROR_BUSY));
            }
            let file = handle.0;
            if !live(file) {
                return Err(SysmonError::Win32(ERROR_INVALID_HANDLE));
            }
            // SAFETY: plain call; the event is closed below or owned by the parked op.
            let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(|e| err(&e))?;
            let mut op = Box::new(Op {
                ov: OVERLAPPED { hEvent: event, ..Default::default() },
                input: input.to_vec(),
                output: vec![0u8; out.len()],
                file,
                event,
            });
            let input_ptr = (!op.input.is_empty()).then(|| op.input.as_ptr().cast());
            let output_ptr = (!op.output.is_empty()).then(|| op.output.as_mut_ptr().cast());
            let (in_len, out_len) = (op.input.len() as u32, op.output.len() as u32);
            // SAFETY: the buffers and the OVERLAPPED live in the boxed op, which is freed only once the operation has
            // completed (or leaked with the reader).
            let issued = unsafe {
                DeviceIoControl(
                    file,
                    code,
                    input_ptr,
                    in_len,
                    output_ptr,
                    out_len,
                    None,
                    Some(std::ptr::addr_of_mut!(op.ov)),
                )
            };
            let wait = match issued {
                Ok(()) => 0,
                Err(e) if win32_of(&e) == ERROR_IO_PENDING => IOCTL_WAIT_MS,
                Err(e) => {
                    close(op.event);
                    return Err(err(&e));
                }
            };
            let mut n = 0u32;
            // SAFETY: the OVERLAPPED of the call above, alive in the box.
            match unsafe { GetOverlappedResultEx(file, &op.ov, &mut n, wait, false) } {
                Ok(()) => {
                    let n = (n as usize).min(out.len());
                    out[..n].copy_from_slice(&op.output[..n]);
                    close(op.event);
                    Ok(n)
                }
                Err(e) if still_pending(&e) => {
                    // SAFETY: cancels this operation only, on its own handle.
                    let _ = unsafe { CancelIoEx(file, Some(std::ptr::addr_of!(op.ov))) };
                    // SAFETY: as above.
                    let settled = unsafe { GetOverlappedResultEx(file, &op.ov, &mut n, CANCEL_WAIT_MS, false) };
                    if matches!(&settled, Err(e) if still_pending(e)) {
                        // The op keeps the handle (closed when the system completes it) and its buffers.
                        handle.0 = HANDLE::default();
                        self.parked.push(op);
                    } else {
                        close(op.event);
                    }
                    Err(SysmonError::Win32(ERROR_TIMEOUT))
                }
                Err(e) => {
                    close(op.event);
                    Err(err(&e))
                }
            }
        }

        fn volume_letters(&mut self) -> u32 {
            // SAFETY: plain query.
            let present = unsafe { GetLogicalDrives() };
            let mut target = [0u16; 512];
            let mut letters = 0u32;
            for bit in 0..26u8 {
                if present & (1 << bit) == 0 {
                    continue;
                }
                let name = [u16::from(b'A' + bit), u16::from(b':'), 0];
                // SAFETY: name is NUL-terminated; target is a writable local buffer whose length the binding passes.
                let n = unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut target[..])) } as usize;
                if n > 0 && is_disk_volume(&target[..n.min(target.len())]) {
                    letters |= 1 << bit;
                }
            }
            letters
        }

        fn now_ms(&mut self) -> u64 {
            self.start.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};
    use windows::Win32::System::Ioctl as io;

    #[test]
    fn offsets_match_the_system_layouts() {
        assert_eq!(size_of::<io::DISK_PERFORMANCE>(), PERFORMANCE_LEN);
        assert_eq!(offset_of!(io::DISK_PERFORMANCE, BytesRead), O_BYTES_READ);
        assert_eq!(offset_of!(io::DISK_PERFORMANCE, BytesWritten), O_BYTES_WRITTEN);
        assert_eq!(offset_of!(io::DISK_PERFORMANCE, IdleTime), O_IDLE_TIME);
        assert_eq!(offset_of!(io::DISK_PERFORMANCE, QueryTime), O_QUERY_TIME);
        assert_eq!(offset_of!(io::STORAGE_DEVICE_DESCRIPTOR, RemovableMedia), O_REMOVABLE);
        assert_eq!(offset_of!(io::STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset), O_VENDOR);
        assert_eq!(offset_of!(io::STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset), O_PRODUCT);
        assert_eq!(size_of::<io::DEVICE_SEEK_PENALTY_DESCRIPTOR>(), SEEK_PENALTY_LEN);
        assert_eq!(offset_of!(io::DEVICE_SEEK_PENALTY_DESCRIPTOR, Size), O_SEEK_SIZE);
        assert_eq!(offset_of!(io::DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty), O_INCURS_SEEK_PENALTY);
        assert_eq!(offset_of!(io::DISK_GEOMETRY_EX, DiskSize), O_DISK_SIZE);
        assert!(size_of::<io::DISK_GEOMETRY_EX>() <= GEOMETRY_BUF);
        assert_eq!(offset_of!(io::VOLUME_DISK_EXTENTS, NumberOfDiskExtents), O_EXTENT_COUNT);
        assert_eq!(offset_of!(io::VOLUME_DISK_EXTENTS, Extents), O_FIRST_EXTENT);
        assert_eq!(size_of::<io::DISK_EXTENT>(), EXTENT_LEN);
        assert_eq!(offset_of!(io::DISK_EXTENT, DiskNumber), 0);
        assert_eq!(size_of::<io::STORAGE_PROPERTY_QUERY>(), property_query(0).len());
    }

    #[test]
    fn codes_match_the_system() {
        assert_eq!(io::IOCTL_DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE);
        assert_eq!(io::IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX);
        assert_eq!(io::IOCTL_STORAGE_QUERY_PROPERTY, IOCTL_STORAGE_QUERY_PROPERTY);
        assert_eq!(
            windows::Win32::Storage::FileSystem::IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS
        );
        assert_eq!(io::StorageDeviceProperty.0 as u32, STORAGE_DEVICE_PROPERTY);
        assert_eq!(io::StorageDeviceSeekPenaltyProperty.0 as u32, STORAGE_DEVICE_SEEK_PENALTY_PROPERTY);
        assert_eq!(windows::Win32::Foundation::ERROR_TIMEOUT.0, ERROR_TIMEOUT);
        assert_eq!(windows::Win32::Foundation::ERROR_BUSY.0, ERROR_BUSY);
    }

    #[test]
    fn only_disk_volumes_count() {
        let w = |s: &str| s.encode_utf16().chain([0, 0]).collect::<Vec<u16>>();
        assert!(win::is_disk_volume(&w(r"\Device\HarddiskVolume3")));
        assert!(!win::is_disk_volume(&w(r"\Device\CdRom0")));
        assert!(!win::is_disk_volume(&w(r"\Device\LanmanRedirector\;Z:0000000000000000\server\share")));
        assert!(!win::is_disk_volume(&w(r"\??\C:\folder")));
        assert!(!win::is_disk_volume(&w(r"\Device\Mup\;WebDavRedirector")));
        assert!(!win::is_disk_volume(&[]));
    }

    #[test]
    fn active_time_is_clamped() {
        let p = PerfCounters { bytes_read: 0, bytes_written: 0, idle: 1_000, query: 10_000 };
        let more_idle = PerfCounters { idle: 30_000_000, query: 10_010_000, ..p };
        assert_eq!(rates(&p, &more_idle, 1000).unwrap().active_percent, 0.0);
        let no_idle = PerfCounters { idle: 1_000, query: 10_010_000, ..p };
        assert_eq!(rates(&p, &no_idle, 1000).unwrap().active_percent, 100.0);
        let quarter = PerfCounters { idle: 7_501_000, query: 10_010_000, ..p };
        assert_eq!(rates(&p, &quarter, 1000).unwrap().active_percent, 25.0);
        assert_eq!(rates(&p, &p, 1000), None, "the query clock did not move");
        assert_eq!(rates(&p, &quarter, 0), None, "no time passed");
        assert!(rates(&p, &quarter, MAX_GAP_MS).is_some());
        assert_eq!(rates(&p, &quarter, MAX_GAP_MS + 1), None, "a pause starts again");
    }

    #[test]
    fn the_real_reader_moves_between_threads() {
        fn send<T: Send>() {}
        send::<DiskState<WinDisks>>();
        send::<DeviceHandle>();
    }
}
