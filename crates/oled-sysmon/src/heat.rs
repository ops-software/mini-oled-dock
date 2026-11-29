//! Heat steps of the metric cells.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HeatStep {
    #[default]
    S0,
    S1,
    S2,
    S3,
    S4,
}

impl HeatStep {
    fn below(self) -> HeatStep {
        match self {
            HeatStep::S4 => HeatStep::S3,
            HeatStep::S3 => HeatStep::S2,
            HeatStep::S2 => HeatStep::S1,
            _ => HeatStep::S0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MetricKind {
    Cpu,
    Memory,
    Io,
    Gpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Machine {
    pub logical_cpus: u32,
    pub total_phys: u64,
}

const MIB: f64 = 1_048_576.0;

/// v: Cpu = % of the whole processor (converted to one-core basis inside), Memory = bytes, Io = bytes/s, Gpu = %.
pub fn heat(kind: MetricKind, v: f64, prev: HeatStep, m: &Machine) -> HeatStep {
    if v.is_nan() {
        return HeatStep::S0;
    }
    let mut raw = HeatStep::S0;
    for s in [HeatStep::S1, HeatStep::S2, HeatStep::S3, HeatStep::S4] {
        if v >= threshold(kind, s, m) {
            raw = s;
        }
    }
    if raw >= prev {
        return raw;
    }
    // Exit hysteresis: leave a step only below 80 % of the threshold that put the cell there.
    let mut s = prev;
    while s > HeatStep::S0 && v < 0.8 * threshold(kind, s, m) {
        s = s.below();
    }
    s.max(raw)
}

/// In the unit of v; S0 -> 0.
pub fn threshold(kind: MetricKind, step: HeatStep, _m: &Machine) -> f64 {
    let i = match step {
        HeatStep::S0 => return 0.0,
        HeatStep::S1 => 0,
        HeatStep::S2 => 1,
        HeatStep::S3 => 2,
        HeatStep::S4 => 3,
    };
    match kind {
        // Absolute, the same on every machine: percent of the whole processor.
        MetricKind::Cpu => [1.0, 5.0, 15.0, 30.0][i],
        // Private working set.
        MetricKind::Memory => [200.0, 512.0, 1024.0, 2048.0][i] * MIB,
        MetricKind::Io => [0.5, 1.0, 5.0, 20.0][i] * MIB,
        MetricKind::Gpu => [10.0, 30.0, 60.0, 90.0][i],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use HeatStep::*;

    const M: Machine = Machine { logical_cpus: 16, total_phys: 32 << 30 };
    const STEPS: [HeatStep; 4] = [S1, S2, S3, S4];

    #[test]
    fn heat_thresholds_table() {
        // (kind, thresholds in the unit of v)
        for kind in [MetricKind::Cpu, MetricKind::Memory, MetricKind::Io, MetricKind::Gpu] {
            for (i, s) in STEPS.iter().enumerate() {
                let t = threshold(kind, *s, &M);
                assert_eq!(heat(kind, t, S0, &M), *s, "{kind:?} at {s:?}");
                let just_below = t * 0.999;
                let want = if i == 0 { S0 } else { STEPS[i - 1] };
                assert_eq!(heat(kind, just_below, S0, &M), want, "{kind:?} below {s:?}");
            }
            assert_eq!(threshold(kind, S0, &M), 0.0);
            assert_eq!(heat(kind, 0.0, S0, &M), S0);
        }
        assert_eq!(threshold(MetricKind::Cpu, S3, &M), 15.0);
        assert_eq!(heat(MetricKind::Cpu, f64::NAN, S3, &M), S0);
    }

    #[test]
    fn heat_absolute_values() {
        // CPU: percent of the whole machine, whatever its size.
        for m in [M, Machine { logical_cpus: 2, total_phys: 4 << 30 }] {
            let at = |v| heat(MetricKind::Cpu, v, S0, &m);
            assert_eq!((at(0.9), at(1.0), at(5.0), at(15.0), at(30.0)), (S0, S1, S2, S3, S4));
            assert_eq!(threshold(MetricKind::Cpu, S4, &m), 30.0);
        }
        // Memory: 200 MiB, 512 MiB, 1 GiB, 2 GiB of private working set.
        let mem = |mib: f64| heat(MetricKind::Memory, mib * MIB, S0, &M);
        assert_eq!((mem(199.0), mem(200.0), mem(512.0), mem(1024.0), mem(2048.0)), (S0, S1, S2, S3, S4));
        // The same on a small machine.
        let small = Machine { logical_cpus: 4, total_phys: 2 << 30 };
        assert_eq!(heat(MetricKind::Memory, 2048.0 * MIB, S0, &small), S4);
        // I/O: 0.5, 1, 5 and 20 MiB/s.
        let io = |mib: f64| heat(MetricKind::Io, mib * MIB, S0, &M);
        assert_eq!((io(0.4), io(0.5), io(1.0), io(5.0), io(20.0)), (S0, S1, S2, S3, S4));
    }

    #[test]
    fn heat_exit_hysteresis() {
        let cpu = |p: f64, prev| heat(MetricKind::Cpu, p, prev, &M);
        assert_eq!(cpu(15.0, S0), S3);
        assert_eq!(cpu(13.0, S3), S3);
        assert_eq!(cpu(11.9, S3), S2);
        // S1 to S0 below 0.8 %.
        assert_eq!(cpu(0.9, S1), S1);
        assert_eq!(cpu(0.7, S1), S0);
        // A deep fall drops several steps at once.
        assert_eq!(cpu(0.5, S4), S0);
        // Rising never waits.
        assert_eq!(cpu(9.0, S0), S2);
    }

    #[test]
    fn heat_memory_and_io_units() {
        assert_eq!(heat(MetricKind::Memory, 512.0 * MIB, S0, &M), S2);
        assert_eq!(heat(MetricKind::Io, 5.0 * MIB, S0, &M), S3);
        assert_eq!(heat(MetricKind::Io, 1_000_000.0, S0, &M), S1);
        assert_eq!(heat(MetricKind::Io, 524_287.0, S0, &M), S0);
    }

    #[test]
    fn zero_cpus_do_not_matter() {
        let m = Machine { logical_cpus: 0, total_phys: 1 << 30 };
        assert_eq!(heat(MetricKind::Cpu, 30.0, S0, &m), S4);
    }
}
