//! What does one full system read cost on this machine: every physical disk, every network adapter and the processor
//! speed, as the system page's thread will read them once per second? Read-only: disks and volumes are opened with no
//! access rights and only asked queries; the interface tables and the processor power records are read. Prints one
//! JSON line with counts and timings, never names, models or addresses.
//!
//! cargo run --release -p oled-sysmon --example sysread_cost [-- --reads 600 --interval-ms 0]
use oled_sysmon::cpuinfo::CpuState;
use oled_sysmon::disk::{DiskState, LAYOUT_MS};
use oled_sysmon::net::NetState;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

#[derive(Debug, PartialEq, Eq)]
struct Args {
    reads: u32,
    interval_ms: u64,
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Args, &'static str> {
    let mut out = Args { reads: 600, interval_ms: 0 };
    let mut it = args.into_iter();
    while let Some(flag) = it.next() {
        let value = it.next().ok_or("a flag is missing its value")?;
        match flag.as_str() {
            "--reads" => {
                out.reads = value.parse().ok().filter(|n| (1..=10_000).contains(n)).ok_or("--reads takes 1..=10000")?
            }
            "--interval-ms" => {
                out.interval_ms = value.parse().ok().filter(|n| *n <= 10_000).ok_or("--interval-ms takes 0..=10000")?
            }
            _ => return Err("unknown flag"),
        }
    }
    Ok(out)
}

/// The value below which p percent of the sorted samples lie (nearest rank).
fn percentile(sorted: &[u64], p: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (sorted.len() * p).div_ceil(100).saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}

fn micros(d: Duration) -> u64 {
    d.as_micros().min(u128::from(u64::MAX)) as u64
}

/// The share of one core, in percent, that this many microseconds of work per read take at one read per second.
fn core_share_at_1hz(us: f64) -> f64 {
    us / 10_000.0
}

/// Kernel plus user time of this thread, microseconds.
fn thread_cpu_us() -> u64 {
    let ft = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    let (mut c, mut e) = (FILETIME::default(), FILETIME::default());
    let (mut k, mut u) = (FILETIME::default(), FILETIME::default());
    // SAFETY: the pseudo-handle of this thread and four local out values.
    match unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) } {
        Ok(()) => (ft(k) + ft(u)) / 10,
        Err(_) => 0,
    }
}

fn run(args: &Args) -> String {
    let mut disks = DiskState::new();
    let mut nets = NetState::new();
    let mut cpu = CpuState::new();
    // The first read also scans the disks and their volumes, which then happens once per LAYOUT_MS.
    let (c0, t0) = (thread_cpu_us(), Instant::now());
    let d = disks.read();
    let n = nets.read();
    let s = cpu.read();
    let (first_us, first_cpu_us) = (micros(t0.elapsed()), thread_cpu_us().saturating_sub(c0));
    let (mut total, mut disk_us, mut net_us, mut cpu_us) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut steady_cpu = 0u64;
    for _ in 0..args.reads {
        if args.interval_ms > 0 {
            std::thread::sleep(Duration::from_millis(args.interval_ms));
        }
        let c = thread_cpu_us();
        let t = Instant::now();
        disks.read();
        let a = t.elapsed();
        nets.read();
        let b = t.elapsed();
        cpu.read();
        let e = t.elapsed();
        steady_cpu += thread_cpu_us().saturating_sub(c);
        total.push(micros(e));
        disk_us.push(micros(a));
        net_us.push(micros(b - a));
        cpu_us.push(micros(e - b));
    }
    for v in [&mut total, &mut disk_us, &mut net_us, &mut cpu_us] {
        v.sort_unstable();
    }
    let reads = f64::from(args.reads);
    let mean_us = total.iter().sum::<u64>() as f64 / reads;
    let cpu_per_read = steady_cpu as f64 / reads;
    // The scan's extra work, spread over the reads of one layout interval.
    let scan_extra = first_us.saturating_sub(percentile(&total, 50)) as f64 / (LAYOUT_MS / 1000) as f64;
    format!(
        concat!(
            "{{\"disks\":{},\"disks_available\":{},\"adapters\":{},\"adapters_connected\":{},\"speed_read\":{},",
            "\"reads\":{},\"interval_ms\":{},\"first_read_us\":{},\"first_read_cpu_us\":{},",
            "\"read_p50_us\":{},\"read_p95_us\":{},\"read_max_us\":{},\"read_mean_us\":{:.1},",
            "\"disk_p50_us\":{},\"net_p50_us\":{},\"cpu_p50_us\":{},\"thread_cpu_us_per_read\":{:.1},",
            "\"core_share_at_1hz_wall_percent\":{:.4},\"core_share_at_1hz_cpu_percent\":{:.4}}}"
        ),
        d.disks.len(),
        d.disks.iter().filter(|d| d.available).count(),
        n.adapters.len(),
        n.adapters.iter().filter(|a| a.connected).count(),
        s.speed.is_some(),
        args.reads,
        args.interval_ms,
        first_us,
        first_cpu_us,
        percentile(&total, 50),
        percentile(&total, 95),
        total.last().copied().unwrap_or(0),
        mean_us,
        percentile(&disk_us, 50),
        percentile(&net_us, 50),
        percentile(&cpu_us, 50),
        cpu_per_read,
        core_share_at_1hz(mean_us + scan_extra),
        core_share_at_1hz(cpu_per_read + scan_extra),
    )
}

fn main() {
    match parse_args(std::env::args().skip(1)) {
        Ok(args) => println!("{}", run(&args)),
        Err(e) => {
            eprintln!("sysread_cost: {e}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Result<Args, &'static str> {
        parse_args(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn flags_parse_with_defaults_and_limits() {
        assert_eq!(args(&[]), Ok(Args { reads: 600, interval_ms: 0 }));
        assert_eq!(args(&["--reads", "60", "--interval-ms", "1000"]), Ok(Args { reads: 60, interval_ms: 1000 }));
        assert!(args(&["--reads", "0"]).is_err());
        assert!(args(&["--reads", "10001"]).is_err());
        assert!(args(&["--interval-ms", "10001"]).is_err());
        assert!(args(&["--reads"]).is_err());
        assert!(args(&["--mode", "x"]).is_err());
    }

    #[test]
    fn percentile_and_share() {
        assert_eq!(percentile(&[], 50), 0);
        assert_eq!(percentile(&[1, 2, 3, 4], 50), 2);
        assert_eq!(percentile(&[1, 2, 3, 4], 95), 4);
        assert_eq!(core_share_at_1hz(5_000.0), 0.5, "5 ms per second is half a percent of a core");
        assert_eq!(core_share_at_1hz(0.0), 0.0);
    }
}
