//! The 60-sample histories the Performance page and the resource strip draw (one ring per series).
//!
//! One push per good frame (a frame with a read error is not good), none while paused, so a paused window shows what it
//! showed. A series with no value yet (the first read of a disk, the first CPU delta) is not pushed: the chart starts
//! empty and fills from the right. A disk or adapter that stops answering after it has samples pushes 0 so its time
//! axis stays aligned with the others.
use crate::engine::frame::Frame;
use crate::engine::need::Need;
use oled_sysmon::net::Adapter;
use oled_sysmon::percore::{core_loads, CoreTimes};
use oled_sysmon::ring::Ring;

/// Samples kept per series.
pub const SAMPLES: usize = 60;

/// One physical disk: active time (0..=100) and read plus write bytes per second.
#[derive(Clone, Debug)]
pub struct DiskSeries {
    pub number: u32,
    pub active: Ring,
    pub throughput: Ring,
}

/// One adapter: received and sent bytes per second.
#[derive(Clone, Debug)]
pub struct NicSeries {
    pub id: u64,
    pub received: Ring,
    pub sent: Ring,
}

#[derive(Clone, Debug)]
pub struct SysHistory {
    cpu: Ring,
    mem: Ring,
    speed: Ring,
    cores: Vec<Ring>,
    disks: Vec<DiskSeries>,
    nics: Vec<NicSeries>,
    prev_cores: Vec<CoreTimes>,
    loads: Vec<f32>,
    pushes: u64,
}

impl Default for SysHistory {
    fn default() -> SysHistory {
        SysHistory {
            cpu: Ring::new(SAMPLES),
            mem: Ring::new(SAMPLES),
            speed: Ring::new(SAMPLES),
            cores: Vec::new(),
            disks: Vec::new(),
            nics: Vec::new(),
            prev_cores: Vec::new(),
            loads: Vec::new(),
            pushes: 0,
        }
    }
}

fn push_or_zero(r: &mut Ring, v: Option<f32>) {
    match v {
        Some(v) => r.push(v),
        None if !r.is_empty() => r.push(0.0),
        None => {}
    }
}

impl SysHistory {
    /// Machine CPU, 0..=100.
    pub fn cpu(&self) -> &Ring {
        &self.cpu
    }
    /// Memory in use, 0..=100.
    pub fn mem(&self) -> &Ring {
        &self.mem
    }
    /// Current CPU clock, MHz.
    pub fn speed(&self) -> &Ring {
        &self.speed
    }
    /// One ring per logical processor, 0..=100.
    pub fn cores(&self) -> &[Ring] {
        &self.cores
    }
    /// In disk-number order.
    pub fn disks(&self) -> &[DiskSeries] {
        &self.disks
    }
    pub fn disk(&self, number: u32) -> Option<&DiskSeries> {
        self.disks.iter().find(|d| d.number == number)
    }
    /// In the order the adapters were first seen.
    pub fn nics(&self) -> &[NicSeries] {
        &self.nics
    }
    pub fn nic(&self, id: u64) -> Option<&NicSeries> {
        self.nics.iter().find(|n| n.id == id)
    }
    /// Frames pushed so far (paused and error frames are not counted).
    pub fn pushes(&self) -> u64 {
        self.pushes
    }

    /// One frame. Returns whether it was pushed: false for a frame with a read error and while paused.
    pub fn push(&mut self, f: &Frame, paused: bool) -> bool {
        if paused || f.error.is_some() {
            return false;
        }
        self.pushes += 1;
        if let Some(c) = f.sys.cpu {
            self.cpu.push(c.fraction());
        }
        if let Some(m) = f.sys.mem {
            self.mem.push(f32::from(m.load_pct));
        }
        // A group whose need is off is reset, not left behind: when it comes back its chart starts empty and fills
        // from the right instead of joining samples from minutes ago. The frame's parts of a group that is off
        // (stale per-core times, a previous read) are never used.
        if f.need.has(Need::PerCore) {
            self.push_cores(&f.sys.cores);
        } else {
            self.cores.clear();
            self.prev_cores.clear();
        }
        let extra = f.sys_extra.as_deref();
        if f.need.has(Need::CpuFacts) {
            if let Some(speed) = extra.and_then(|x| x.cpu).and_then(|c| c.speed) {
                self.speed.push(speed.current_mhz as f32);
            }
        } else {
            self.speed.clear();
        }
        match extra.and_then(|x| x.disks.as_ref()) {
            Some(d) if f.need.has(Need::Disks) => self.push_disks(d),
            _ if !f.need.has(Need::Disks) => self.disks.clear(),
            _ => {}
        }
        match extra.and_then(|x| x.nics.as_ref()) {
            Some(n) if f.need.has(Need::Nics) => self.push_nics(&n.adapters),
            _ if !f.need.has(Need::Nics) => self.nics.clear(),
            _ => {}
        }
        true
    }

    fn push_cores(&mut self, now: &[CoreTimes]) {
        if now.is_empty() {
            return;
        }
        if self.prev_cores.len() == now.len() {
            core_loads(&self.prev_cores, now, &mut self.loads);
            self.cores.resize_with(now.len(), || Ring::new(SAMPLES));
            for (r, v) in self.cores.iter_mut().zip(&self.loads) {
                r.push(*v);
            }
        } else {
            // The count changed (or the first frame): the rings start over.
            self.cores.clear();
        }
        self.prev_cores.clear();
        self.prev_cores.extend_from_slice(now);
    }

    fn push_disks(&mut self, report: &oled_sysmon::disk::DiskReport) {
        self.disks.retain(|s| report.disks.iter().any(|d| d.number == s.number));
        for d in &report.disks {
            if self.disk(d.number).is_none() {
                self.disks.push(DiskSeries {
                    number: d.number,
                    active: Ring::new(SAMPLES),
                    throughput: Ring::new(SAMPLES),
                });
            }
        }
        self.disks.sort_by_key(|s| s.number);
        for d in &report.disks {
            let Some(s) = self.disks.iter_mut().find(|s| s.number == d.number) else { continue };
            push_or_zero(&mut s.active, d.rates.map(|r| r.active_percent));
            push_or_zero(&mut s.throughput, d.rates.map(|r| (r.read_bytes_per_s + r.write_bytes_per_s) as f32));
        }
    }

    fn push_nics(&mut self, adapters: &[Adapter]) {
        self.nics.retain(|s| adapters.iter().any(|a| a.id == s.id));
        for a in adapters {
            if self.nic(a.id).is_none() {
                self.nics.push(NicSeries { id: a.id, received: Ring::new(SAMPLES), sent: Ring::new(SAMPLES) });
            }
        }
        for a in adapters {
            let Some(s) = self.nics.iter_mut().find(|s| s.id == a.id) else { continue };
            push_or_zero(&mut s.received, a.rates.map(|r| r.received_bytes_per_s as f32));
            push_or_zero(&mut s.sent, a.rates.map(|r| r.sent_bytes_per_s as f32));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::need::NeedSet;
    use crate::engine::sysinfo::SysExtra;
    use oled_sysmon::cpu::CpuDelta;
    use oled_sysmon::cpuinfo::{CpuReading, CpuSpeed};
    use oled_sysmon::disk::{Disk, DiskKind, DiskRates, DiskReport};
    use oled_sysmon::mem::MemSample;
    use oled_sysmon::net::{AdapterKind, NetRates, NetReport};
    use oled_sysmon::SysmonError;
    use std::sync::Arc;

    fn mem(load: u8) -> MemSample {
        MemSample {
            load_pct: load,
            total_phys: 100,
            avail_phys: 100 - u64::from(load),
            commit_total: 0,
            commit_limit: 100,
        }
    }

    fn frame(cpu_busy: u64, load: u8) -> Frame {
        let mut f = Frame::default();
        f.sys.cpu = Some(CpuDelta { d_idle: 100 - cpu_busy, d_total: 100 });
        f.sys.mem = Some(mem(load));
        f
    }

    fn values(r: &Ring) -> Vec<f32> {
        (0..r.len()).rev().filter_map(|b| r.get(b)).collect()
    }

    fn disk(number: u32, rates: Option<(f32, f64, f64)>) -> Disk {
        Disk {
            number,
            available: true,
            kind: DiskKind::Ssd,
            model: None,
            capacity_bytes: None,
            removable: false,
            volumes: vec![],
            rates: rates.map(|(a, r, w)| DiskRates { active_percent: a, read_bytes_per_s: r, write_bytes_per_s: w }),
        }
    }

    fn nic(id: u64, rates: Option<(f64, f64)>) -> Adapter {
        Adapter {
            id,
            index: id as u32,
            name: String::new(),
            description: String::new(),
            kind: AdapterKind::Ethernet,
            physical: true,
            connected: true,
            link_tx_bits_per_s: None,
            link_rx_bits_per_s: None,
            rates: rates.map(|(r, s)| NetRates { received_bytes_per_s: r, sent_bytes_per_s: s }),
        }
    }

    fn with_extra(mut f: Frame, x: SysExtra) -> Frame {
        f.need = NeedSet::EMPTY.with(Need::Disks).with(Need::Nics).with(Need::CpuFacts);
        f.sys_extra = Some(Arc::new(x));
        f
    }

    #[test]
    fn rings_wrap_at_sixty() {
        let mut h = SysHistory::default();
        for i in 0..75u32 {
            assert!(h.push(&frame(u64::from(i % 100), (i % 100) as u8), false));
        }
        assert_eq!((h.cpu().len(), h.cpu().capacity(), h.mem().len()), (SAMPLES, SAMPLES, SAMPLES));
        // The newest at the end, the oldest 60 pushes back.
        assert_eq!(h.mem().get(0), Some(74.0));
        assert_eq!(h.mem().get(59), Some(15.0));
        assert_eq!(h.pushes(), 75);
    }

    #[test]
    fn one_push_per_good_frame() {
        let mut h = SysHistory::default();
        h.push(&frame(10, 20), false);
        h.push(&frame(30, 40), false);
        assert_eq!(values(h.cpu()), vec![10.0, 30.0]);
        assert_eq!(values(h.mem()), vec![20.0, 40.0]);
        let mut bad = frame(99, 99);
        bad.error = Some(SysmonError::Status(-5));
        assert!(!h.push(&bad, false));
        assert_eq!((h.cpu().len(), h.mem().len(), h.pushes()), (2, 2, 2));
    }

    #[test]
    fn frozen_while_paused() {
        let mut h = SysHistory::default();
        h.push(&frame(10, 20), false);
        for _ in 0..5 {
            assert!(!h.push(&frame(90, 90), true));
        }
        assert_eq!(values(h.cpu()), vec![10.0]);
        assert_eq!(h.pushes(), 1);
        assert!(h.push(&frame(50, 50), false));
        assert_eq!(values(h.cpu()), vec![10.0, 50.0]);
    }

    #[test]
    fn unmeasured_values_are_not_pushed() {
        let mut h = SysHistory::default();
        let mut f = Frame::default();
        f.sys.mem = Some(mem(30));
        assert!(h.push(&f, false));
        assert!(h.cpu().is_empty());
        assert_eq!(h.mem().len(), 1);
    }

    fn cores(rows: &[(u64, u64)]) -> Vec<CoreTimes> {
        // (kernel incl. idle, user); idle is half the kernel time.
        rows.iter().map(|&(k, u)| CoreTimes { idle: k / 2, kernel: k, user: u, dpc: 0, interrupt: 0 }).collect()
    }

    #[test]
    fn one_ring_per_logical_processor() {
        let mut h = SysHistory::default();
        let mut f = want(Frame::default(), &[Need::PerCore]);
        f.sys.cores = cores(&[(0, 0), (0, 0), (0, 0)]);
        h.push(&f, false);
        assert!(h.cores().is_empty(), "the first frame has no delta");
        f.sys.cores = cores(&[(100, 0), (100, 100), (100, 0)]);
        h.push(&f, false);
        assert_eq!(h.cores().len(), 3);
        assert!(h.cores().iter().all(|r| r.len() == 1));
        // Core 1 did twice the work of core 0 over the same wall time.
        let (a, b) = (h.cores()[0].get(0).unwrap(), h.cores()[1].get(0).unwrap());
        assert!(b > a && (0.0..=100.0).contains(&b), "{a} {b}");
        f.sys.cores = cores(&[(200, 0), (200, 100), (200, 0)]);
        h.push(&f, false);
        assert!(h.cores().iter().all(|r| r.len() == 2));
    }

    #[test]
    fn a_new_processor_count_starts_over() {
        let mut h = SysHistory::default();
        let mut f = want(Frame::default(), &[Need::PerCore]);
        for n in [2usize, 2, 2, 4, 4] {
            f.sys.cores = cores(&vec![(100 * h.pushes() + 100, 10); n]);
            h.push(&f, false);
        }
        assert_eq!(h.cores().len(), 4);
        assert!(h.cores().iter().all(|r| r.len() == 1));
    }

    #[test]
    fn disk_rings_follow_the_report() {
        let mut h = SysHistory::default();
        let mk = |disks: Vec<Disk>| {
            with_extra(Frame::default(), SysExtra { seq: 1, disks: Some(DiskReport { disks }), ..Default::default() })
        };
        // First read: no rates yet, no samples.
        h.push(&mk(vec![disk(0, None)]), false);
        assert_eq!(h.disks().len(), 1);
        assert!(h.disk(0).unwrap().active.is_empty());
        h.push(&mk(vec![disk(0, Some((12.0, 1000.0, 500.0))), disk(1, None)]), false);
        assert_eq!(values(&h.disk(0).unwrap().active), vec![12.0]);
        assert_eq!(values(&h.disk(0).unwrap().throughput), vec![1500.0]);
        assert!(h.disk(1).unwrap().active.is_empty());
        // Disk 0 stops answering: 0 keeps its axis. Disk 1 starts.
        h.push(&mk(vec![disk(0, None), disk(1, Some((50.0, 0.0, 0.0)))]), false);
        assert_eq!(values(&h.disk(0).unwrap().active), vec![12.0, 0.0]);
        assert_eq!(values(&h.disk(1).unwrap().active), vec![50.0]);
        // Disk 0 goes: its rings go.
        h.push(&mk(vec![disk(1, Some((60.0, 0.0, 0.0)))]), false);
        assert!(h.disk(0).is_none());
        assert_eq!(h.disks().len(), 1);
        assert_eq!(values(&h.disk(1).unwrap().active), vec![50.0, 60.0]);
    }

    #[test]
    fn disks_stay_in_number_order() {
        let mut h = SysHistory::default();
        let report = |ns: &[u32]| {
            with_extra(
                Frame::default(),
                SysExtra {
                    disks: Some(DiskReport { disks: ns.iter().map(|n| disk(*n, None)).collect() }),
                    ..Default::default()
                },
            )
        };
        h.push(&report(&[2]), false);
        h.push(&report(&[0, 2]), false);
        assert_eq!(h.disks().iter().map(|d| d.number).collect::<Vec<_>>(), vec![0, 2]);
    }

    #[test]
    fn adapter_rings_follow_the_report() {
        let mut h = SysHistory::default();
        let mk = |ads: Vec<Adapter>| {
            with_extra(
                Frame::default(),
                SysExtra { nics: Some(NetReport { available: true, adapters: ads }), ..Default::default() },
            )
        };
        h.push(&mk(vec![nic(7, None)]), false);
        assert!(h.nic(7).unwrap().received.is_empty());
        h.push(&mk(vec![nic(7, Some((100.0, 20.0)))]), false);
        h.push(&mk(vec![nic(7, Some((300.0, 40.0))), nic(9, Some((1.0, 2.0)))]), false);
        assert_eq!(values(&h.nic(7).unwrap().received), vec![100.0, 300.0]);
        assert_eq!(values(&h.nic(7).unwrap().sent), vec![20.0, 40.0]);
        assert_eq!(values(&h.nic(9).unwrap().received), vec![1.0]);
        h.push(&mk(vec![nic(9, Some((5.0, 6.0)))]), false);
        assert!(h.nic(7).is_none());
        assert_eq!(h.nics().len(), 1);
    }

    #[test]
    fn cpu_speed_ring() {
        let mut h = SysHistory::default();
        let reading = |mhz| CpuReading { speed: Some(CpuSpeed { current_mhz: mhz, base_mhz: 3000 }), uptime_ms: 1 };
        h.push(&with_extra(Frame::default(), SysExtra { cpu: Some(reading(3420)), ..Default::default() }), false);
        h.push(
            &with_extra(
                Frame::default(),
                SysExtra { cpu: Some(CpuReading { speed: None, uptime_ms: 2 }), ..Default::default() },
            ),
            false,
        );
        h.push(&want(Frame::default(), &[Need::CpuFacts]), false);
        assert_eq!(values(h.speed()), vec![3420.0]);
    }

    fn want(mut f: Frame, needs: &[Need]) -> Frame {
        f.need = needs.iter().fold(NeedSet::EMPTY, |s, n| s.with(*n));
        f
    }

    #[test]
    fn stale_core_times_without_the_need_are_not_pushed() {
        let mut h = SysHistory::default();
        let mut f = Frame::default();
        // The host does not clear sys.cores when nothing fills it: old snapshots stay, one per buffer.
        for k in [300u64, 100, 200, 300, 100, 200] {
            f.sys.cores = cores(&[(k, k), (k, 0)]);
            assert!(h.push(&f, false));
        }
        assert!(h.cores().is_empty());
        // The need comes: the grid starts empty and fills from real deltas only.
        let mut f = want(Frame::default(), &[Need::PerCore]);
        f.sys.cores = cores(&[(100, 0), (100, 0)]);
        h.push(&f, false);
        assert!(h.cores().is_empty());
        f.sys.cores = cores(&[(200, 0), (200, 0)]);
        h.push(&f, false);
        assert!(h.cores().iter().all(|r| r.len() == 1));
    }

    #[test]
    fn processor_rings_reset_when_the_need_goes() {
        let mut h = SysHistory::default();
        let mut f = want(Frame::default(), &[Need::PerCore]);
        for k in [100u64, 200, 300] {
            f.sys.cores = cores(&[(k, 0), (k, 0)]);
            h.push(&f, false);
        }
        assert_eq!(h.cores().len(), 2);
        f.need = NeedSet::EMPTY;
        h.push(&f, false);
        assert!(h.cores().is_empty());
        f.need = NeedSet::EMPTY.with(Need::PerCore);
        f.sys.cores = cores(&[(400, 0), (400, 0)]);
        h.push(&f, false);
        assert!(h.cores().is_empty(), "no delta against a snapshot from before the gap");
    }

    fn extra_all() -> SysExtra {
        SysExtra {
            seq: 1,
            disks: Some(DiskReport { disks: vec![disk(0, Some((10.0, 1.0, 1.0)))] }),
            nics: Some(NetReport { available: true, adapters: vec![nic(1, Some((1.0, 2.0)))] }),
            cpu: Some(CpuReading { speed: Some(CpuSpeed { current_mhz: 3000, base_mhz: 3000 }), uptime_ms: 1 }),
            ..Default::default()
        }
    }

    #[test]
    fn disks_reset_when_their_need_is_off() {
        let mut h = SysHistory::default();
        let on = want(with_extra(Frame::default(), extra_all()), &[Need::Disks]);
        h.push(&on, false);
        h.push(&on, false);
        assert_eq!(values(&h.disk(0).unwrap().active).len(), 2);
        // Off for a while, the previous read may still ride on the first frame after the change.
        let off = want(with_extra(Frame::default(), extra_all()), &[]);
        h.push(&off, false);
        assert!(h.disks().is_empty());
        h.push(&on, false);
        assert_eq!(values(&h.disk(0).unwrap().active), vec![10.0]);
    }

    #[test]
    fn adapters_reset_when_their_need_is_off() {
        let mut h = SysHistory::default();
        let on = want(with_extra(Frame::default(), extra_all()), &[Need::Nics]);
        h.push(&on, false);
        h.push(&on, false);
        assert_eq!(h.nic(1).unwrap().received.len(), 2);
        h.push(&want(with_extra(Frame::default(), extra_all()), &[]), false);
        assert!(h.nics().is_empty());
        h.push(&on, false);
        assert_eq!(values(&h.nic(1).unwrap().received), vec![1.0]);
    }

    #[test]
    fn speed_resets_when_its_need_is_off() {
        let mut h = SysHistory::default();
        let on = want(with_extra(Frame::default(), extra_all()), &[Need::CpuFacts]);
        h.push(&on, false);
        h.push(&on, false);
        assert_eq!(h.speed().len(), 2);
        h.push(&want(with_extra(Frame::default(), extra_all()), &[]), false);
        assert!(h.speed().is_empty());
        h.push(&on, false);
        assert_eq!(h.speed().len(), 1);
    }

    #[test]
    fn a_group_is_pushed_only_with_its_need() {
        let mut h = SysHistory::default();
        h.push(&want(with_extra(Frame::default(), extra_all()), &[Need::Disks]), false);
        assert!(h.nics().is_empty() && h.speed().is_empty() && h.disks().len() == 1);
    }

    #[test]
    fn no_extra_leaves_the_sys_rings_alone() {
        let mut h = SysHistory::default();
        h.push(&frame(10, 10), false);
        assert!(h.disks().is_empty() && h.nics().is_empty() && h.speed().is_empty() && h.cores().is_empty());
    }
}
