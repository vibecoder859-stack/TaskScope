use super::{Key, Process};
use std::{collections::HashMap, sync::Arc};

#[derive(Default, Clone)]
pub struct Usage {
    pub name: Arc<str>,
    pub cpu_ms: u64,
    pub read: u64,
    pub written: u64,
    pub peak: u64,
}
#[derive(Default)]
pub struct History {
    previous: HashMap<Key, [u64; 3]>,
    totals: HashMap<Arc<str>, (Usage, u64)>,
    current: HashMap<Key, [u64; 3]>,
}
impl History {
    pub fn record(&mut self, processes: &mut [Process], seconds: Option<f64>) -> Vec<Usage> {
        self.current.clear();
        for p in processes {
            if p.key.pid == 0 {
                continue;
            }
            let app = if p.path.is_empty() { &p.name } else { &p.path };
            let (usage, rss) = self.totals.entry(app.clone()).or_insert_with(|| {
                (
                    Usage {
                        name: p.name.clone(),
                        ..Default::default()
                    },
                    0,
                )
            });
            *rss += p.memory;
            usage.peak = usage.peak.max(*rss);
            let counter_key = Key {
                pid: p.key.pid,
                born: p.counter_birth.max(p.key.born),
            };
            if counter_key.born == 0 {
                continue;
            }
            self.current.insert(counter_key, p.counters);
            if let Some(prev) = self.previous.get(&counter_key) {
                let [cpu, read, written] =
                    std::array::from_fn(|i| p.counters[i].saturating_sub(prev[i]));
                usage.cpu_ms += cpu;
                usage.read += read;
                usage.written += written;
                p.disk = seconds.map_or(0, |s| {
                    ((read as f64 + written as f64) / s.max(0.001)) as u64
                });
            } else {
                p.disk = 0;
            }
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        let mut rows: Vec<_> = self
            .totals
            .values_mut()
            .map(|(usage, rss)| {
                *rss = 0;
                usage.clone()
            })
            .collect();
        rows.sort_unstable_by(|a, b| b.cpu_ms.cmp(&a.cpu_ms).then(a.name.cmp(&b.name)));
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simultaneous_processes_share_peak_and_keep_unverified_actions_blocked() {
        let mut history = History::default();
        let mut processes = [1, 2].map(|pid| Process {
            key: Key { pid, born: 0 },
            counter_birth: 15,
            name: "same.exe".into(),
            memory: 20,
            ..Default::default()
        });
        history.record(&mut processes, None);
        processes[0].counters = [42, 60, 10];
        processes[1].counters = [7, 200, 0];
        processes[1].counter_birth = 16;
        let rows = history.record(&mut processes, Some(2.));
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].cpu_ms, rows[0].peak, rows[0].read), (42, 40, 60));
        assert_eq!(processes[0].key.born, 0);
        assert_eq!(processes[0].disk, 35);
        assert_eq!(processes[1].disk, 0);
    }
    #[test]
    fn counts_only_observed_intervals_and_keeps_exited_apps() {
        let mut h = History::default();
        let mut p = [Process {
            key: Key { pid: 100, born: 20 },
            counters: [3000, 5000, 4000],
            memory: 800,
            ..Default::default()
        }];
        assert_eq!(h.record(&mut p, None)[0].cpu_ms, 0);
        p[0].counters = [3050, 6000, 4000];
        assert_eq!(h.record(&mut p, Some(2.))[0].cpu_ms, 50);
        assert_eq!(p[0].disk, 500);
        p[0].key.born = 21;
        p[0].counters = [7000, 9000, 7000];
        h.record(&mut p, Some(1.));
        let totals = h.record(&mut [], Some(1.));
        assert_eq!(totals[0].read, 1000);
        assert_eq!(totals[0].peak, 800);
    }
}
