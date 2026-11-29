//! The system readers on recorded structures and on a played machine: disks (performance, descriptor, seek penalty,
//! geometry, volume extents), adapters (the interface table, addresses) and the processor (power records, topology).
//! The fixtures under fixtures/sysread are records in the system layouts (64-bit Windows) with invented values:
//! nothing in them comes from a real machine. No test here opens a device, except the ignored smoke test.
use oled_sysmon::cpuinfo::{self, CpuArch, CpuOs, CpuSpeed, CpuState};
use oled_sysmon::disk::{
    self, DiskKind, DiskOs, DiskState, PerfCounters, ERROR_TIMEOUT, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
    IOCTL_DISK_PERFORMANCE, IOCTL_STORAGE_QUERY_PROPERTY, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, MAX_DISKS, MAX_GAP_MS,
    RETRY_MS,
};
use oled_sysmon::net::{self, AdapterAddresses, AdapterKind, NetOs, NetState, IF_ROW2_LEN};
use oled_sysmon::SysmonError;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::rc::Rc;

const PERFORMANCE: &[u8] = include_bytes!("fixtures/sysread/disk-performance.bin");
const DESCRIPTOR_NVME: &[u8] = include_bytes!("fixtures/sysread/descriptor-nvme.bin");
const DESCRIPTOR_USB: &[u8] = include_bytes!("fixtures/sysread/descriptor-usb.bin");
const DESCRIPTOR_ATA: &[u8] = include_bytes!("fixtures/sysread/descriptor-ata.bin");
const SEEK_SSD: &[u8] = include_bytes!("fixtures/sysread/seek-penalty-ssd.bin");
const SEEK_HDD: &[u8] = include_bytes!("fixtures/sysread/seek-penalty-hdd.bin");
const GEOMETRY: &[u8] = include_bytes!("fixtures/sysread/geometry.bin");
const EXTENTS_ONE: &[u8] = include_bytes!("fixtures/sysread/extents-one.bin");
const EXTENTS_SPAN: &[u8] = include_bytes!("fixtures/sysread/extents-span.bin");
const IF_TABLE: &[u8] = include_bytes!("fixtures/sysread/if-table.bin");
const POWER: &[u8] = include_bytes!("fixtures/sysread/power-info.bin");
const TOPOLOGY: &[u8] = include_bytes!("fixtures/sysread/topology.bin");
const SOCKADDR_IN: &[u8] = include_bytes!("fixtures/sysread/sockaddr-in.bin");
const SOCKADDR_IN6: &[u8] = include_bytes!("fixtures/sysread/sockaddr-in6.bin");

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_FILE_NOT_FOUND: u32 = 2;

// ---- disks: recorded structures ----

/// The first DISK_PERFORMANCE record with its counters replaced (offsets of BytesRead, BytesWritten, IdleTime, QueryTime).
fn perf(read: u64, written: u64, idle: u64, query: u64) -> Vec<u8> {
    let mut b = PERFORMANCE[..88].to_vec();
    for (at, v) in [(0, read), (8, written), (32, idle), (56, query)] {
        b[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    b
}

#[test]
fn performance_records_parse() {
    let a = disk::parse_performance(&PERFORMANCE[..88]).unwrap();
    assert_eq!(
        a,
        PerfCounters {
            bytes_read: 1_000_000_000,
            bytes_written: 500_000_000,
            idle: 9_000_000_000,
            query: 10_000_000_000
        }
    );
    let b = disk::parse_performance(&PERFORMANCE[88..]).unwrap();
    let r = disk::rates(&a, &b, 1000).unwrap();
    assert_eq!(r.read_bytes_per_s, 12_582_912.0);
    assert_eq!(r.write_bytes_per_s, 4_194_304.0);
    assert!((r.active_percent - 12.0).abs() < 1e-4, "{}", r.active_percent);
    let half = disk::rates(&a, &b, 2000).unwrap();
    assert_eq!(half.read_bytes_per_s, 6_291_456.0, "rates follow the reader's clock");
    assert!(disk::parse_performance(&PERFORMANCE[..63]).is_none(), "short");
    let mut negative = PERFORMANCE[..88].to_vec();
    negative[0..8].copy_from_slice(&(-5i64).to_le_bytes());
    assert!(disk::parse_performance(&negative).is_none(), "a negative counter");
}

#[test]
fn a_counter_going_back_gives_no_rates() {
    let a = disk::parse_performance(&perf(100, 100, 50, 1_000)).unwrap();
    let backs =
        [perf(99, 200, 60, 2_000), perf(200, 99, 60, 2_000), perf(200, 200, 40, 2_000), perf(200, 200, 60, 900)];
    for back in backs {
        let b = disk::parse_performance(&back).unwrap();
        assert_eq!(disk::rates(&a, &b, 1000), None, "{b:?}");
    }
}

#[test]
fn active_time_stays_between_0_and_100() {
    let a = disk::parse_performance(&perf(0, 0, 0, 0)).unwrap();
    let idle_past_query = disk::parse_performance(&perf(0, 0, 20_000_000, 10_000_000)).unwrap();
    assert_eq!(disk::rates(&a, &idle_past_query, 1000).unwrap().active_percent, 0.0);
    let never_idle = disk::parse_performance(&perf(0, 0, 0, 10_000_000)).unwrap();
    assert_eq!(disk::rates(&a, &never_idle, 1000).unwrap().active_percent, 100.0);
    for idle in [0u64, 1, 2_500_000, 9_999_999, 10_000_000, 10_000_001, u64::from(u32::MAX)] {
        let b = disk::parse_performance(&perf(0, 0, idle, 10_000_000)).unwrap();
        let p = disk::rates(&a, &b, 1000).unwrap().active_percent;
        assert!((0.0..=100.0).contains(&p), "{idle}: {p}");
    }
}

#[test]
fn descriptors_give_model_and_removability() {
    let nvme = disk::parse_device_descriptor(DESCRIPTOR_NVME).unwrap();
    assert_eq!(nvme.model.as_deref(), Some("EXAMPLE NVME SSD 1TB"));
    assert!(!nvme.removable);
    let usb = disk::parse_device_descriptor(DESCRIPTOR_USB).unwrap();
    assert_eq!(usb.model.as_deref(), Some("Example Flash Drive"), "vendor joined, padding trimmed");
    assert!(usb.removable);
    let ata = disk::parse_device_descriptor(DESCRIPTOR_ATA).unwrap();
    assert_eq!(ata.model.as_deref(), Some("EXAMPLE HDD 2TB"), "a bus name standing as the vendor is dropped");
    let cut = disk::parse_device_descriptor(&DESCRIPTOR_NVME[..41]).unwrap();
    assert_eq!(cut.model.as_deref(), Some("E"), "a string cut by the buffer end stops there");
    let header_only = disk::parse_device_descriptor(&DESCRIPTOR_NVME[..20]).unwrap();
    assert_eq!(header_only.model, None, "offsets past the end give no model");
    assert!(disk::parse_device_descriptor(&DESCRIPTOR_NVME[..10]).is_none());
}

#[test]
fn seek_penalty_geometry_and_extents_parse() {
    assert_eq!(disk::parse_seek_penalty(SEEK_SSD), Some(DiskKind::Ssd));
    assert_eq!(disk::parse_seek_penalty(SEEK_HDD), Some(DiskKind::Hdd));
    assert_eq!(disk::parse_seek_penalty(&SEEK_HDD[..8]), None);
    let mut small = SEEK_HDD.to_vec();
    small[4..8].copy_from_slice(&8u32.to_le_bytes());
    assert_eq!(disk::parse_seek_penalty(&small), None, "a descriptor that says it ends before the flag");
    assert_eq!(disk::parse_geometry_size(GEOMETRY), Some(2_000_398_934_016));
    assert_eq!(disk::parse_geometry_size(&GEOMETRY[..30]), None);
    assert_eq!(disk::parse_extents(EXTENTS_ONE), vec![0]);
    assert_eq!(disk::parse_extents(EXTENTS_SPAN), vec![1, 2]);
    let mut lying = EXTENTS_ONE.to_vec();
    lying[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(disk::parse_extents(&lying), vec![0], "a count past the bytes stops at the end");
    assert!(disk::parse_extents(&[]).is_empty());
    let q = disk::property_query(disk::STORAGE_DEVICE_SEEK_PENALTY_PROPERTY);
    assert_eq!(q, [7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
}

// ---- disks: a played machine ----

#[derive(Clone)]
struct FakeDisk {
    perf: Result<Vec<u8>, u32>,
    descriptor: Result<Vec<u8>, u32>,
    seek: Result<Vec<u8>, u32>,
    geometry: Result<Vec<u8>, u32>,
}

impl FakeDisk {
    fn ssd() -> FakeDisk {
        FakeDisk {
            perf: Ok(perf(0, 0, 0, 0)),
            descriptor: Ok(DESCRIPTOR_NVME.to_vec()),
            seek: Ok(SEEK_SSD.to_vec()),
            geometry: Ok(GEOMETRY.to_vec()),
        }
    }
    fn hanging() -> FakeDisk {
        FakeDisk {
            perf: Err(ERROR_TIMEOUT),
            descriptor: Err(ERROR_TIMEOUT),
            seek: Err(ERROR_TIMEOUT),
            geometry: Err(ERROR_TIMEOUT),
        }
    }
}

#[derive(Default)]
struct DiskWorld {
    now: u64,
    disks: BTreeMap<u32, FakeDisk>,
    volumes: BTreeMap<u8, Vec<u8>>,
    opens: Vec<u32>,
    /// (disk number, IOCTL code) of every control call on a disk.
    calls: Vec<(u32, u32)>,
}

impl DiskWorld {
    fn calls_to(&self, disk: u32, code: u32) -> usize {
        self.calls.iter().filter(|c| **c == (disk, code)).count()
    }
}

struct FakeDisks(Rc<RefCell<DiskWorld>>);

enum FakeHandle {
    Disk(u32),
    Volume(u8),
}

impl DiskOs for FakeDisks {
    type Handle = FakeHandle;

    fn open_disk(&mut self, number: u32) -> Result<FakeHandle, SysmonError> {
        let mut w = self.0.borrow_mut();
        w.opens.push(number);
        if w.disks.contains_key(&number) {
            Ok(FakeHandle::Disk(number))
        } else {
            Err(SysmonError::Win32(ERROR_FILE_NOT_FOUND))
        }
    }

    fn open_volume(&mut self, letter: u8) -> Result<FakeHandle, SysmonError> {
        let w = self.0.borrow();
        w.volumes.contains_key(&letter).then_some(FakeHandle::Volume(letter)).ok_or(SysmonError::Win32(2))
    }

    fn control(
        &mut self,
        handle: &mut FakeHandle,
        code: u32,
        input: &[u8],
        out: &mut [u8],
    ) -> Result<usize, SysmonError> {
        let mut w = self.0.borrow_mut();
        let answer = match *handle {
            FakeHandle::Disk(n) => {
                w.calls.push((n, code));
                let d = w.disks.get(&n).cloned().ok_or(SysmonError::Win32(ERROR_FILE_NOT_FOUND))?;
                match code {
                    IOCTL_DISK_PERFORMANCE => d.perf,
                    IOCTL_STORAGE_QUERY_PROPERTY => match input.first() {
                        Some(0) => d.descriptor,
                        Some(7) => d.seek,
                        _ => Err(ERROR_INVALID_FUNCTION),
                    },
                    IOCTL_DISK_GET_DRIVE_GEOMETRY_EX => d.geometry,
                    _ => Err(ERROR_INVALID_FUNCTION),
                }
            }
            FakeHandle::Volume(l) => match code {
                IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS => Ok(w.volumes[&l].clone()),
                _ => Err(ERROR_INVALID_FUNCTION),
            },
        };
        let bytes = answer.map_err(SysmonError::Win32)?;
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        Ok(n)
    }

    fn volume_letters(&mut self) -> u32 {
        self.0.borrow().volumes.keys().fold(0, |m, l| m | 1 << (l - b'A'))
    }

    fn now_ms(&mut self) -> u64 {
        self.0.borrow().now
    }
}

fn disk_machine(disks: &[(u32, FakeDisk)]) -> (Rc<RefCell<DiskWorld>>, DiskState<FakeDisks>) {
    let world = Rc::new(RefCell::new(DiskWorld::default()));
    world.borrow_mut().disks = disks.iter().cloned().collect();
    let state = DiskState::with_os(FakeDisks(world.clone()));
    (world, state)
}

#[test]
fn the_first_read_gives_no_rates_then_deltas_follow() {
    let (world, mut state) = disk_machine(&[(0, FakeDisk::ssd())]);
    world.borrow_mut().disks.get_mut(&0).unwrap().perf = Ok(PERFORMANCE[..88].to_vec());
    let first = state.read();
    assert_eq!(first.disks.len(), 1);
    let d = &first.disks[0];
    assert!(d.available && d.rates.is_none(), "{d:?}");
    assert_eq!(
        (d.kind, d.model.as_deref(), d.capacity_bytes),
        (DiskKind::Ssd, Some("EXAMPLE NVME SSD 1TB"), Some(2_000_398_934_016))
    );
    assert_eq!(first.busiest_percent(), None);
    {
        let mut w = world.borrow_mut();
        w.now = 1000;
        w.disks.get_mut(&0).unwrap().perf = Ok(PERFORMANCE[88..].to_vec());
    }
    let second = state.read();
    let r = second.disks[0].rates.expect("rates on the second read");
    assert_eq!((r.read_bytes_per_s, r.write_bytes_per_s), (12_582_912.0, 4_194_304.0));
    assert!((r.active_percent - 12.0).abs() < 1e-4);
    assert_eq!(second.total_bytes_per_s(), Some(12_582_912.0 + 4_194_304.0));
    assert!((second.busiest_percent().unwrap() - 12.0).abs() < 1e-4);
}

#[test]
fn a_counter_reset_skips_one_read_then_rates_resume() {
    let (world, mut state) = disk_machine(&[(0, FakeDisk::ssd())]);
    let step = |t: u64, p: Vec<u8>, state: &mut DiskState<FakeDisks>| {
        let mut w = world.borrow_mut();
        w.now = t;
        w.disks.get_mut(&0).unwrap().perf = Ok(p);
        drop(w);
        state.read().disks[0].rates
    };
    assert!(step(0, perf(5_000, 5_000, 0, 10_000_000), &mut state).is_none());
    assert!(step(1000, perf(6_000, 6_000, 5_000_000, 20_000_000), &mut state).is_some());
    assert!(step(2000, perf(10, 10, 0, 30_000_000), &mut state).is_none(), "counters went back");
    let r = step(3000, perf(1_010, 2_010, 5_000_000, 40_000_000), &mut state).unwrap();
    assert_eq!((r.read_bytes_per_s, r.write_bytes_per_s, r.active_percent), (1_000.0, 2_000.0, 50.0));
    let paused = 3000 + MAX_GAP_MS + 1;
    assert!(step(paused, perf(9_000, 9_000, 6_000_000, 50_000_000), &mut state).is_none(), "after a pause");
    assert!(step(paused + 1000, perf(9_100, 9_000, 7_000_000, 60_000_000), &mut state).is_some());
}

#[test]
fn layout_fields_a_disk_does_not_give_stay_unknown() {
    let usb = FakeDisk {
        perf: Ok(perf(0, 0, 0, 0)),
        descriptor: Ok(DESCRIPTOR_USB.to_vec()),
        seek: Err(ERROR_INVALID_FUNCTION),
        geometry: Err(5),
    };
    let hdd = FakeDisk { seek: Ok(SEEK_HDD.to_vec()), descriptor: Ok(DESCRIPTOR_ATA.to_vec()), ..FakeDisk::ssd() };
    let (_, mut state) = disk_machine(&[(1, usb), (3, hdd)]);
    let r = state.read();
    let numbers: Vec<u32> = r.disks.iter().map(|d| d.number).collect();
    assert_eq!(numbers, [1, 3], "disk-number order, gaps kept");
    let usb = &r.disks[0];
    assert!(usb.available, "an unsupported query is not a failure");
    assert_eq!((usb.kind, usb.capacity_bytes, usb.removable), (DiskKind::Unknown, None, true));
    assert_eq!(usb.model.as_deref(), Some("Example Flash Drive"));
    assert_eq!((r.disks[1].kind, r.disks[1].model.as_deref()), (DiskKind::Hdd, Some("EXAMPLE HDD 2TB")));
}

#[test]
fn a_disk_that_times_out_is_retried_once_a_minute() {
    let slow = FakeDisk { perf: Err(ERROR_TIMEOUT), ..FakeDisk::ssd() };
    let (world, mut state) = disk_machine(&[(0, FakeDisk::ssd()), (1, slow)]);
    for s in 0..=125u64 {
        world.borrow_mut().now = s * 1000;
        let before = world.borrow().calls.len();
        let r = state.read();
        let d1 = r.disks.iter().find(|d| d.number == 1).expect("the slow disk stays listed");
        assert!(!d1.available && d1.rates.is_none(), "at {s} s: {d1:?}");
        assert!(r.disks[0].available, "the other disk is not held up");
        let per_read = world.borrow().calls.len() - before;
        assert!(per_read <= 8, "a bounded number of calls per read: {per_read} at {s} s");
    }
    let w = world.borrow();
    assert_eq!(w.calls_to(1, IOCTL_DISK_PERFORMANCE), 3, "at 0, 60 and 120 s only");
    assert_eq!(w.calls_to(0, IOCTL_DISK_PERFORMANCE), 126, "every read");
    assert_eq!(RETRY_MS, 60_000);
}

#[test]
fn a_hanging_disk_gets_one_call_a_minute() {
    let (world, mut state) = disk_machine(&[(0, FakeDisk::ssd()), (2, FakeDisk::hanging())]);
    for s in 0..=179u64 {
        world.borrow_mut().now = s * 1000;
        state.read();
    }
    let w = world.borrow();
    let to_hanging = w.calls.iter().filter(|c| c.0 == 2).count();
    assert_eq!(to_hanging, 3, "the first stalled call of each minute stops the rest: {:?}", w.calls);
    assert_eq!(w.opens.iter().filter(|n| **n == 2).count(), 3);
}

#[test]
fn a_disk_that_recovers_reports_rates_from_its_second_good_read() {
    let slow = FakeDisk { perf: Err(ERROR_TIMEOUT), ..FakeDisk::ssd() };
    let (world, mut state) = disk_machine(&[(0, slow)]);
    assert!(!state.read().disks[0].available);
    {
        let mut w = world.borrow_mut();
        w.now = 60_000;
        w.disks.get_mut(&0).unwrap().perf = Ok(perf(0, 0, 0, 10_000_000));
    }
    let back = state.read();
    assert!(back.disks[0].available && back.disks[0].rates.is_none(), "{:?}", back.disks[0]);
    {
        let mut w = world.borrow_mut();
        w.now = 61_000;
        w.disks.get_mut(&0).unwrap().perf = Ok(perf(1_000, 0, 10_000_000, 20_000_000));
    }
    let r = state.read().disks[0].rates.unwrap();
    assert_eq!((r.read_bytes_per_s, r.active_percent), (1_000.0, 0.0));
}

#[test]
fn removed_disks_leave_and_new_ones_appear_at_the_next_scan() {
    let (world, mut state) = disk_machine(&[(0, FakeDisk::ssd()), (1, FakeDisk::ssd())]);
    assert_eq!(state.read().disks.len(), 2);
    {
        let mut w = world.borrow_mut();
        w.now = 5_000;
        w.disks.remove(&1);
    }
    assert_eq!(state.read().disks.iter().map(|d| d.number).collect::<Vec<_>>(), [0]);
    {
        let mut w = world.borrow_mut();
        w.now = 30_000;
        w.disks.insert(4, FakeDisk::ssd());
    }
    assert_eq!(state.read().disks.len(), 1, "not probed before the next scan");
    world.borrow_mut().now = 60_000;
    assert_eq!(state.read().disks.iter().map(|d| d.number).collect::<Vec<_>>(), [0, 4]);
    let w = world.borrow();
    let probes_of_9 = w.opens.iter().filter(|n| **n == 9).count();
    assert_eq!(probes_of_9, 2, "missing numbers are probed once per scan");
    assert_eq!(w.opens.iter().filter(|n| **n == MAX_DISKS - 1).count(), 2);
    assert!(!w.opens.contains(&MAX_DISKS));
}

#[test]
fn volumes_map_onto_their_disks() {
    let (world, mut state) = disk_machine(&[(0, FakeDisk::ssd()), (1, FakeDisk::ssd()), (2, FakeDisk::ssd())]);
    {
        let mut w = world.borrow_mut();
        w.volumes.insert(b'C', EXTENTS_ONE.to_vec());
        w.volumes.insert(b'D', EXTENTS_ONE.to_vec());
        w.volumes.insert(b'E', disk_extents(&[1]));
        w.volumes.insert(b'F', EXTENTS_SPAN.to_vec());
        w.volumes.insert(b'G', disk_extents(&[7]));
    }
    let r = state.read();
    let volumes: Vec<(u32, String)> = r.disks.iter().map(|d| (d.number, d.volumes.iter().collect())).collect();
    assert_eq!(volumes, [(0, "CD".to_string()), (1, "EF".to_string()), (2, "F".to_string())]);
}

/// VOLUME_DISK_EXTENTS with one extent per disk number, built on the recorded single-extent answer.
fn disk_extents(disks: &[u32]) -> Vec<u8> {
    let extent = &EXTENTS_ONE[8..32];
    let mut b = (disks.len() as u32).to_le_bytes().to_vec();
    b.extend_from_slice(&[0; 4]);
    for d in disks {
        let mut e = extent.to_vec();
        e[0..4].copy_from_slice(&d.to_le_bytes());
        b.extend_from_slice(&e);
    }
    b
}

// ---- adapters ----

fn rows() -> Vec<Vec<u8>> {
    IF_TABLE.chunks_exact(IF_ROW2_LEN).map(<[u8]>::to_vec).collect()
}

/// Offsets inside MIB_IF_ROW2 the tests rewrite: OperStatus, MediaConnectState, InOctets, OutOctets.
fn set_u32(row: &mut [u8], at: usize, v: u32) {
    row[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn set_u64(row: &mut [u8], at: usize, v: u64) {
    row[at..at + 8].copy_from_slice(&v.to_le_bytes());
}
const OPER: usize = 1156;
const MEDIA: usize = 1164;
const IN_OCTETS: usize = 1208;
const OUT_OCTETS: usize = 1280;
/// Rows of the recorded table.
const WIFI: usize = 2;
const VETHERNET: usize = 5;
const MINIPORT: usize = 9;

#[derive(Default)]
struct NetWorld {
    now: u64,
    rows: Vec<Vec<u8>>,
    fail: bool,
    /// LUIDs with an IP interface.
    ip: Vec<u64>,
    ip_fail: bool,
    ip_calls: u32,
    address_calls: u32,
    addresses: Vec<IpAddr>,
}

struct FakeNet(Rc<RefCell<NetWorld>>);

impl NetOs for FakeNet {
    fn if_table(&mut self, out: &mut Vec<u8>) -> Result<usize, SysmonError> {
        let w = self.0.borrow();
        if w.fail {
            return Err(SysmonError::Win32(ERROR_INVALID_FUNCTION));
        }
        out.clear();
        w.rows.iter().for_each(|r| out.extend_from_slice(r));
        Ok(w.rows.len())
    }
    fn ip_interfaces(&mut self, out: &mut Vec<u64>) -> Result<(), SysmonError> {
        let mut w = self.0.borrow_mut();
        w.ip_calls += 1;
        if w.ip_fail {
            return Err(SysmonError::Win32(ERROR_INVALID_FUNCTION));
        }
        out.clone_from(&w.ip);
        Ok(())
    }
    fn now_ms(&mut self) -> u64 {
        self.0.borrow().now
    }
    fn addresses(&mut self, _luid: u64) -> Result<Vec<IpAddr>, SysmonError> {
        let mut w = self.0.borrow_mut();
        w.address_calls += 1;
        Ok(w.addresses.clone())
    }
}

fn luid(row: &[u8]) -> u64 {
    u64::from_le_bytes(row[..8].try_into().unwrap())
}

fn net_machine() -> (Rc<RefCell<NetWorld>>, NetState<FakeNet>) {
    let rows = rows();
    let ip = rows.iter().enumerate().filter(|(i, _)| *i != MINIPORT).map(|(_, r)| luid(r)).collect();
    let world = Rc::new(RefCell::new(NetWorld { rows, ip, ..NetWorld::default() }));
    let state = NetState::with_os(FakeNet(world.clone()));
    (world, state)
}

#[test]
fn interface_rows_parse() {
    let all: Vec<net::IfRow> = rows().iter().map(|r| net::parse_if_row(r).unwrap()).collect();
    assert_eq!(all.len(), 10);
    let wifi = &all[WIFI];
    assert_eq!((wifi.alias.as_str(), wifi.description.as_str()), ("Wi-Fi", "Example Wireless AX Adapter"));
    assert_eq!((wifi.index, wifi.if_type, wifi.physical_medium), (12, 71, 9));
    assert_eq!((wifi.tx_link_bits_per_s, wifi.rx_link_bits_per_s), (866_700_000, 1_200_900_000));
    assert_eq!((wifi.in_octets, wifi.out_octets), (5_000_000_000, 400_000_000));
    assert!(wifi.physical() && wifi.connected() && wifi.listed(false), "a physical adapter needs no IP");
    assert_eq!(wifi.kind(), AdapterKind::WiFi);
    assert_eq!(all[1].kind(), AdapterKind::Ethernet);
    assert_eq!(all[8].kind(), AdapterKind::Bluetooth);
    assert!(net::parse_if_row(&IF_TABLE[..IF_ROW2_LEN - 1]).is_none());
}

#[test]
fn physical_adapters_are_listed_always_virtual_ones_only_while_connected() {
    let (world, mut state) = net_machine();
    let r = state.read();
    assert!(r.available);
    let names: Vec<(&str, bool, bool)> =
        r.adapters.iter().map(|a| (a.name.as_str(), a.connected, a.physical)).collect();
    assert_eq!(
        names,
        [("Wi-Fi", true, true), ("vEthernet (Example)", true, false), ("Ethernet", false, true)],
        "connected first; no loopback, filter layer, disconnected virtual adapter, transition tunnel or VPN at rest"
    );
    assert_eq!(r.adapters[0].link_rx_bits_per_s, Some(1_200_900_000));
    assert_eq!(r.adapters[2].link_rx_bits_per_s, None, "no link while unplugged");
    {
        let mut w = world.borrow_mut();
        set_u32(&mut w.rows[VETHERNET], OPER, 2);
        set_u32(&mut w.rows[VETHERNET], MEDIA, 2);
        w.now = 1000;
    }
    assert!(state.read().adapters.iter().all(|a| a.name != "vEthernet (Example)"), "gone while down");
    {
        let mut w = world.borrow_mut();
        set_u32(&mut w.rows[VETHERNET], OPER, 1);
        set_u32(&mut w.rows[VETHERNET], MEDIA, 1);
        w.now = 2000;
    }
    let back = state.read();
    let v = back.adapters.iter().find(|a| a.name == "vEthernet (Example)").expect("back while up");
    assert!(v.rates.is_none(), "its first read after coming back has no rates");
}

#[test]
fn connected_virtual_adapters_without_ip_stay_out() {
    let (world, mut state) = net_machine();
    let names = |r: &net::NetReport| r.adapters.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
    let r = state.read();
    assert!(!names(&r).contains(&"Local Area Connection* 3".to_string()), "a hidden miniport: up, no IP");
    assert_eq!(world.borrow().ip_calls, 1);
    world.borrow_mut().ip_fail = true;
    let r = state.read();
    assert!(names(&r).contains(&"Local Area Connection* 3".to_string()), "without the IP table nothing is hidden");
    {
        let mut w = world.borrow_mut();
        for row in [VETHERNET, MINIPORT] {
            set_u32(&mut w.rows[row], OPER, 2);
        }
        w.ip_calls = 0;
    }
    let r = state.read();
    assert_eq!(names(&r), ["Wi-Fi", "Ethernet"]);
    assert_eq!(world.borrow().ip_calls, 0, "no virtual adapter could be listed (loopback and tunnels never are)");
}

#[test]
fn adapter_rates_come_from_octet_deltas() {
    let (world, mut state) = net_machine();
    let first = state.read();
    assert!(first.adapters.iter().all(|a| a.rates.is_none()));
    assert_eq!(first.received_bytes_per_s(), None);
    {
        let mut w = world.borrow_mut();
        set_u64(&mut w.rows[WIFI], IN_OCTETS, 5_000_000_000 + 1_250_000);
        set_u64(&mut w.rows[WIFI], OUT_OCTETS, 400_000_000 + 125_000);
        set_u64(&mut w.rows[VETHERNET], IN_OCTETS, 20_000_000 + 1_000);
        w.now = 1000;
    }
    let r = state.read();
    let wifi = r.adapters[0].rates.unwrap();
    assert_eq!((wifi.received_bytes_per_s, wifi.sent_bytes_per_s), (1_250_000.0, 125_000.0));
    assert_eq!(r.received_bytes_per_s(), Some(1_251_000.0), "all connected adapters");
    assert_eq!(r.sent_bytes_per_s(), Some(125_000.0));
    world.borrow_mut().now = 3000;
    let idle = state.read().adapters[0].rates.unwrap();
    assert_eq!(idle.received_bytes_per_s, 0.0);
}

#[test]
fn octet_counters_wrap_at_32_bits_and_a_reset_skips_one_read() {
    let (world, mut state) = net_machine();
    let at = |t: u64, rx: u64, state: &mut NetState<FakeNet>| {
        let mut w = world.borrow_mut();
        set_u64(&mut w.rows[WIFI], IN_OCTETS, rx);
        w.now = t;
        drop(w);
        state.read().adapters[0].rates
    };
    assert!(at(0, 0xFFFF_FF00, &mut state).is_none());
    assert_eq!(at(1000, 0x100, &mut state).unwrap().received_bytes_per_s, 512.0, "wrapped");
    assert!(at(2000, 50, &mut state).is_none(), "a step back that is no wrap is a reset");
    assert_eq!(at(3000, 1_050, &mut state).unwrap().received_bytes_per_s, 1_000.0);
    assert!(at(3000, 2_000, &mut state).is_none(), "no time passed");
    assert!(at(3000 + MAX_GAP_MS + 1, 90_000_000, &mut state).is_none(), "a read after a pause starts again");
    assert_eq!(at(4000 + MAX_GAP_MS + 1, 90_000_500, &mut state).unwrap().received_bytes_per_s, 500.0);
}

#[test]
fn a_failed_table_is_a_quiet_not_available() {
    let (world, mut state) = net_machine();
    state.read();
    world.borrow_mut().fail = true;
    let r = state.read();
    assert!(!r.available && r.adapters.is_empty());
    world.borrow_mut().fail = false;
    world.borrow_mut().now = 1000;
    let r = state.read();
    assert!(r.available && r.adapters.iter().all(|a| a.rates.is_none()), "rates start again after a failure");
}

#[test]
fn addresses_are_read_only_on_demand_and_never_printed() {
    let (world, mut state) = net_machine();
    world.borrow_mut().addresses = vec![
        IpAddr::V6("fe80::10".parse().unwrap()),
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)),
        IpAddr::V6("2001:db8::10".parse().unwrap()),
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)),
    ];
    for t in 0..5 {
        world.borrow_mut().now = t * 1000;
        state.read();
    }
    assert_eq!(world.borrow().address_calls, 0, "read never asks for addresses");
    let id = state.read().adapters[0].id;
    let a = state.addresses(id).unwrap();
    assert_eq!(world.borrow().address_calls, 1);
    assert_eq!(a.ipv4, [Ipv4Addr::new(192, 0, 2, 10)], "each once");
    assert_eq!(a.ipv6, ["2001:db8::10".parse::<Ipv6Addr>().unwrap(), "fe80::10".parse().unwrap()]);
    let printed = format!("{a:?}");
    assert!(!printed.contains("192.0.2") && !printed.contains("db8") && !printed.contains("fe80"), "{printed}");
}

#[test]
fn socket_addresses_parse() {
    assert_eq!(net::parse_sockaddr(SOCKADDR_IN), Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10))));
    assert_eq!(net::parse_sockaddr(SOCKADDR_IN6), Some(IpAddr::V6("2001:db8::10".parse().unwrap())));
    assert_eq!(net::parse_sockaddr(&SOCKADDR_IN6[..20]), None, "short");
    let mut other = SOCKADDR_IN.to_vec();
    other[0] = 17;
    assert_eq!(net::parse_sockaddr(&other), None, "another family");
    assert_eq!(AdapterAddresses::from_ips([]), AdapterAddresses::default());
}

// ---- processor ----

#[test]
fn power_records_give_current_and_base_speed() {
    assert_eq!(
        cpuinfo::parse_power(POWER),
        Some(CpuSpeed { current_mhz: 2_600, base_mhz: 2_900 }),
        "unfilled records skipped"
    );
    assert_eq!(cpuinfo::parse_power(&POWER[..24]), Some(CpuSpeed { current_mhz: 2_900, base_mhz: 2_900 }));
    assert_eq!(cpuinfo::parse_power(&POWER[192..]), None, "only unfilled records");
    assert_eq!(cpuinfo::parse_power(&[]), None);
}

#[test]
fn topology_gives_cores_threads_sockets_and_caches() {
    let t = cpuinfo::parse_topology(TOPOLOGY).unwrap();
    assert_eq!((t.cores, t.logical, t.sockets), (4, 8, 1));
    assert_eq!(t.l1_bytes, 4 * (48 + 32) * 1024, "data and instruction caches of every core");
    assert_eq!(t.l2_bytes, 4 * 1_310_720);
    assert_eq!(t.l3_bytes, 12 * 1024 * 1024);
    let cut = cpuinfo::parse_topology(&TOPOLOGY[..100]).unwrap();
    assert_eq!(cut.cores, 2, "a record cut by the end is not read");
}

struct FakeCpu {
    power: Option<Vec<u8>>,
    topology: Option<Vec<u8>>,
    topology_calls: Rc<RefCell<u32>>,
    tick: u64,
}

impl CpuOs for FakeCpu {
    fn power(&mut self, out: &mut [u8]) -> Result<(), SysmonError> {
        let p = self.power.as_ref().ok_or(SysmonError::Status(0xC000_0023u32 as i32))?;
        let n = p.len().min(out.len());
        out[..n].copy_from_slice(&p[..n]);
        Ok(())
    }
    fn logical(&mut self) -> u32 {
        8
    }
    fn tick_ms(&mut self) -> u64 {
        self.tick
    }
    fn topology(&mut self, out: &mut Vec<u8>) -> Result<(), SysmonError> {
        *self.topology_calls.borrow_mut() += 1;
        out.clear();
        out.extend_from_slice(self.topology.as_ref().ok_or(SysmonError::Win32(ERROR_INVALID_FUNCTION))?);
        Ok(())
    }
    fn virtualization(&mut self) -> bool {
        true
    }
    fn arch(&mut self) -> u16 {
        9
    }
}

#[test]
fn the_processor_reader_reads_speed_each_time_and_facts_once() {
    let calls = Rc::new(RefCell::new(0));
    let os = FakeCpu {
        power: Some(POWER.to_vec()),
        topology: Some(TOPOLOGY.to_vec()),
        topology_calls: calls.clone(),
        tick: 273_175_000,
    };
    let mut state = CpuState::with_os(os);
    let r = state.read();
    assert_eq!(
        r.speed,
        Some(CpuSpeed { current_mhz: 2_600, base_mhz: 2_900 }),
        "8 logical: the trailing records unread"
    );
    assert_eq!(r.uptime_ms, 273_175_000);
    for _ in 0..3 {
        let f = state.facts();
        assert_eq!((f.arch, f.logical, f.virtualization), (CpuArch::X64, 8, true));
        assert_eq!(f.topology.map(|t| (t.cores, t.sockets)), Some((4, 1)));
    }
    assert_eq!(*calls.borrow(), 1, "facts are read once");
}

#[test]
fn a_failed_processor_query_is_a_quiet_none() {
    let os = FakeCpu { power: None, topology: None, topology_calls: Rc::new(RefCell::new(0)), tick: 5 };
    let mut state = CpuState::with_os(os);
    assert_eq!(state.read().speed, None);
    let f = state.facts();
    assert_eq!((f.topology, f.logical), (None, 8));
}

// ---- this machine ----

/// Reads this machine's disks, adapters and processor (read-only: devices opened with no access rights) and prints
/// counts only. Run by hand: cargo test -p oled-sysmon --test sysread -- --ignored --nocapture
#[test]
#[ignore]
fn smoke_this_machine_read_only() {
    let mut disks = DiskState::new();
    let mut nets = NetState::new();
    let mut cpu = CpuState::new();
    disks.read();
    nets.read();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let d = disks.read();
    let n = nets.read();
    let c = cpu.read();
    let f = cpu.facts();
    for disk in d.disks.iter().filter(|d| d.available) {
        let r = disk.rates.expect("an available disk has rates on its second read");
        assert!((0.0..=100.0).contains(&r.active_percent));
        assert!(r.read_bytes_per_s >= 0.0 && r.write_bytes_per_s >= 0.0);
    }
    assert!(n.available, "the interface table reads without rights");
    assert!(c.speed.is_some_and(|s| s.base_mhz > 0) && c.uptime_ms > 0);
    assert!(f.logical >= 1 && f.topology.is_some_and(|t| t.cores >= 1 && t.logical == f.logical));
    println!(
        "disks: {} ({} available, {} with a model, {} with volumes); adapters: {} ({} connected, {} physical); \
         logical processors: {}",
        d.disks.len(),
        d.disks.iter().filter(|d| d.available).count(),
        d.disks.iter().filter(|d| d.model.is_some()).count(),
        d.disks.iter().filter(|d| !d.volumes.is_empty()).count(),
        n.adapters.len(),
        n.adapters.iter().filter(|a| a.connected).count(),
        n.adapters.iter().filter(|a| a.physical).count(),
        f.logical,
    );
}
