mod gpu;
mod network;
mod processes;
use processes::Sampler;
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

pub mod history;
pub mod performance;
pub mod services;
pub mod sessions;
pub mod startup;

#[derive(Default)]
pub struct Inventory {
    pub services: Vec<services::Service>,
    pub startup: Vec<startup::Startup>,
    pub sessions: Vec<sessions::Session>,
    pub startup_errors: Vec<String>,
    pub service_error: Option<String>,
    pub session_error: Option<String>,
    pub ready: bool,
}
impl Inventory {
    fn load() -> Self {
        let (startup, startup_errors) = startup::list();
        let services = services::list();
        let users = sessions::list();
        Self {
            startup,
            startup_errors,
            service_error: services.as_ref().err().cloned(),
            services: services.unwrap_or_default(),
            session_error: users.as_ref().err().cloned(),
            sessions: users.unwrap_or_default(),
            ready: true,
        }
    }
}
pub fn inventory(
    repaint: impl Fn() + Send + 'static,
) -> (mpsc::Sender<()>, mpsc::Receiver<Arc<Inventory>>) {
    let (request, refresh) = mpsc::channel();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        loop {
            if tx.send(Arc::new(Inventory::load())).is_err() {
                break;
            }
            repaint();
            if let Err(mpsc::RecvTimeoutError::Disconnected) =
                refresh.recv_timeout(Duration::from_secs(5))
            {
                break;
            }
        }
    });
    (request, rx)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Key {
    pub pid: u32,
    // Exact Windows creation timestamp in 100 ns units. Zero means inaccessible.
    pub born: u64,
}

#[derive(Clone, Default, Debug)]
pub struct Process {
    pub key: Key,
    pub parent: Option<u32>,
    pub name: Arc<str>,
    pub cpu: f32,
    pub memory: u64,
    pub disk: u64,
    pub critical: bool,
    pub user: Arc<str>,
    pub path: Arc<str>,
    pub command: Arc<str>,
    pub session: Option<u32>,
    pub priority: u32,
    pub affinity: Option<(usize, usize)>,
    pub counters: [u64; 3],
    // A snapshot can supply a creation time even if opening a handle is
    // denied. Use it only for counter deltas, never to authorize an action.
    pub counter_birth: u64,
}

#[derive(Default)]
pub struct Snapshot {
    pub processes: Vec<Process>,
    pub cpu: Option<f32>,
    pub memory: u64,
    pub total: u64,
    pub charts: performance::Charts,
    pub history: Vec<history::Usage>,
}

pub fn collect(
    interval: Arc<std::sync::atomic::AtomicU64>,
    repaint: impl Fn() + Send + 'static,
) -> mpsc::Receiver<Result<Arc<Snapshot>, String>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut sampler = Sampler::default();
        let mut perf = performance::Performance::new();
        let mut last = None;
        let mut history = history::History::default();

        loop {
            let start = Instant::now();
            let mut snapshot = match sampler.sample() {
                Ok(snapshot) => snapshot,
                Err(e) => {
                    if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(Err(e)) {
                        break;
                    }
                    repaint();
                    std::thread::sleep(Duration::from_secs(
                        interval.load(std::sync::atomic::Ordering::Relaxed),
                    ));
                    continue;
                }
            };
            snapshot.history = history.record(
                &mut snapshot.processes,
                last.map(|t| start.duration_since(t).as_secs_f64()),
            );
            snapshot.charts = perf.update(
                &snapshot,
                last.map(|t| start.duration_since(t).as_secs_f64().max(0.001)),
            );
            // Keep accumulating history even when a minimized window isn't draining frames.
            match tx.try_send(Ok(Arc::new(snapshot))) {
                Ok(()) => repaint(),
                Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => break,
            }
            last = Some(start);
            let period = interval.load(std::sync::atomic::Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(period).saturating_sub(start.elapsed()));
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_inventory() {
        let list = Inventory::load();
        println!(
            "Services: {} ({:?}), startup: {} ({:?}), sessions: {} ({:?})",
            list.services.len(),
            list.service_error,
            list.startup.len(),
            list.startup_errors,
            list.sessions.len(),
            list.session_error
        );
        assert!(list.service_error.is_some() || !list.services.is_empty());
        assert!(list.services.iter().all(|s| !s.name.is_empty()));
        assert!(
            list.sessions
                .iter()
                .all(|s| s.id != 0 && !s.name.is_empty())
        );
    }
    #[test]
    fn live_snapshot_includes_this_process() {
        let s = Sampler::default().sample().unwrap();
        assert!(s.total > 0);
        let this = s
            .processes
            .iter()
            .find(|p| p.key.pid == std::process::id())
            .unwrap();
        assert_ne!(this.key.born, 0);
        assert!(!this.command.is_empty() && !this.path.is_empty());
        assert!(this.affinity.is_some() && this.priority != 0 && this.session.is_some());
        println!(
            "{} processes, {} with user data, {} with command lines",
            s.processes.len(),
            s.processes.iter().filter(|p| !p.user.is_empty()).count(),
            s.processes.iter().filter(|p| !p.command.is_empty()).count()
        );
    }
}
