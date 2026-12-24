use super::{gpu::Gpu, network::Network};
use std::collections::VecDeque;
use windows::{
    Win32::System::Performance::*,
    core::{PCWSTR, w},
};

pub const SAMPLES: usize = 60;
pub type Point = [Option<f32>; 5];

#[derive(Default, Clone)]
pub struct Charts {
    pub points: VecDeque<Point>,
    pub gpu: String,
    pub cpu: String,
}
impl Charts {
    fn push(&mut self, p: Point) {
        if self.points.len() == SAMPLES {
            self.points.pop_front();
        }
        self.points.push_back(p);
    }
}

pub(super) struct Counter(PDH_HQUERY, PDH_HCOUNTER);
impl Counter {
    pub(super) fn new(path: PCWSTR) -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut counter = Self(query, PDH_HCOUNTER::default());
            if PdhAddEnglishCounterW(query, path, 0, &mut counter.1) != 0 {
                return None;
            }
            Some(counter)
        }
    }
    pub(super) fn rate(&self) -> Option<f32> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        unsafe {
            if PdhCollectQueryData(self.0) != 0
                || PdhGetFormattedCounterValue(self.1, PDH_FMT_DOUBLE, None, &mut v) != 0
                || v.CStatus > 1
            {
                return None;
            }
            Some(v.Anonymous.doubleValue as f32)
        }
    }
}
impl Drop for Counter {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.0);
        }
    }
}

fn cpu_brand() -> String {
    use std::arch::x86_64::__cpuid;
    let mut bytes = Vec::with_capacity(48);
    if __cpuid(0x80000000).eax >= 0x80000004 {
        for leaf in 0x80000002..=0x80000004 {
            let r = __cpuid(leaf);
            for v in [r.eax, r.ebx, r.ecx, r.edx] {
                bytes.extend(v.to_le_bytes());
            }
        }
    }
    String::from_utf8_lossy(&bytes)
        .trim_matches(char::from(0))
        .trim()
        .into()
}

pub struct Performance {
    disk: Option<Counter>,
    network: Network,
    gpu: Option<Gpu>,
    charts: Charts,
}
impl Performance {
    pub fn new() -> Self {
        Self {
            // Physical throughput, independent of pipes and other process I/O.
            disk: Counter::new(w!(r"\PhysicalDisk(_Total)\Disk Bytes/sec")),
            network: Network::default(),
            gpu: Gpu::new(),
            charts: Charts {
                cpu: cpu_brand(),
                gpu: "Busiest adapter".into(),
                points: VecDeque::with_capacity(SAMPLES),
            },
        }
    }
    pub fn update(&mut self, s: &super::Snapshot, seconds: Option<f64>) -> Charts {
        let disk = self.disk.as_ref().and_then(Counter::rate);
        let network = self.network.sample(seconds);
        let gpu = self
            .gpu
            .as_mut()
            .and_then(|g| g.sample(&mut self.charts.gpu));
        self.charts.push([
            s.cpu,
            (s.total != 0).then(|| s.memory as f32 * 100. / s.total as f32),
            disk,
            network,
            gpu,
        ]);
        self.charts.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolling_window_preserves_gaps() {
        let mut charts = Charts::default();
        for i in 0..=SAMPLES {
            charts.push([Some(i as f32), None, None, None, None])
        }
        assert_eq!(charts.points.len(), SAMPLES);
        assert_eq!(charts.points[0][0], Some(1.));
        assert_eq!(charts.points[0][4], None);
    }
    #[test]
    #[ignore = "Local sampler timing diagnostic"]
    fn sampler_cost() {
        use std::time::Instant;
        let mut sampler = super::super::Sampler::default();
        let mut perf = Performance::new();

        let mut history = crate::data::history::History::default();
        for _ in 0..4 {
            let start = Instant::now();
            let mut snapshot = sampler.sample().unwrap();
            let processes = start.elapsed();
            let timer = Instant::now();
            history.record(&mut snapshot.processes, Some(1.));
            let record = timer.elapsed();
            let timer = Instant::now();
            perf.update(&snapshot, Some(1.));
            let graphs = timer.elapsed();
            let timer = Instant::now();
            let _ = super::super::Inventory::load();
            println!(
                "Processes {processes:?}, history {record:?}, graphs {graphs:?}, inventory {:?}",
                timer.elapsed()
            );
            std::thread::sleep(std::time::Duration::from_millis(750));
        }
    }
    #[test]
    fn live_counters() {
        let mut perf = Performance::new();
        let mut sampler = super::super::Sampler::default();
        let start = std::time::Instant::now();
        let first = sampler.sample().unwrap();
        perf.update(&first, None);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let next = sampler.sample().unwrap();
        let charts = perf.update(&next, Some(start.elapsed().as_secs_f64()));
        let p = charts.points.back().unwrap();
        println!("CPU, memory, disk, network, GPU: {p:?} ({})", charts.gpu);
        assert!(p[0].is_some() && p[1].is_some());
        assert!(p.iter().flatten().all(|v| v.is_finite() && *v >= 0.));
    }
}
