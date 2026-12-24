use crate::data::{Key, Process, startup::Startup};
use std::{collections::HashSet, sync::mpsc};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE},
        System::Threading::*,
    },
    core::{BOOL, Error},
};
pub mod services;
mod startup;
pub const PRIORITIES: [(&str, PROCESS_CREATION_FLAGS); 5] = [
    ("Low", IDLE_PRIORITY_CLASS),
    ("Below normal", BELOW_NORMAL_PRIORITY_CLASS),
    ("Normal", NORMAL_PRIORITY_CLASS),
    ("Above normal", ABOVE_NORMAL_PRIORITY_CLASS),
    ("High", HIGH_PRIORITY_CLASS),
];

pub fn explain(e: Error) -> String {
    match e.code().0 as u32 & 0xffff {
        5 | 740 | 1314 => "Access denied. Administrator rights may be required.".into(),
        87 | 1168 => "The target no longer exists or the setting is invalid.".into(),
        _ => e.to_string(),
    }
}

pub fn protected(pid: u32, name: &str) -> bool {
    pid <= 4
        || pid == std::process::id()
        || [
            "smss.exe",
            "csrss.exe",
            "wininit.exe",
            "services.exe",
            "lsass.exe",
            "winlogon.exe",
            "system",
            "registry",
            "secure system",
        ]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

pub(crate) struct Handle(pub(crate) HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
impl Handle {
    fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self, String> {
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | rights, false, pid) }
            .map(Self)
            .map_err(explain)
    }
    fn info(&self) -> Result<(u64, bool), String> {
        let mut birth = FILETIME::default();
        let mut critical = BOOL::default();
        unsafe {
            GetProcessTimes(
                self.0,
                &mut birth,
                &mut FILETIME::default(),
                &mut FILETIME::default(),
                &mut FILETIME::default(),
            )
            .map_err(explain)?;
            IsProcessCritical(self.0, &mut critical).map_err(explain)?;
        }
        Ok((
            (birth.dwHighDateTime as u64) << 32 | birth.dwLowDateTime as u64,
            critical.as_bool(),
        ))
    }
    fn checked(p: &Process, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self, String> {
        if p.critical || protected(p.key.pid, &p.name) {
            return Err("Critical or protected process. Action blocked.".into());
        }
        let h = Self::open(p.key.pid, rights)?;
        let (born, critical) = h.info()?;
        if critical {
            return Err("Critical system process. Action blocked.".into());
        }
        if born == 0 || born != p.key.born {
            return Err("Process exited or its PID was reused. Refresh and select again.".into());
        }
        Ok(h)
    }
}

#[derive(Default)]
pub struct Identity {
    pub born: u64,
    pub critical: bool,
    pub affinity: Option<(usize, usize)>,
    pub priority: u32,
}
pub fn identity(pid: u32) -> Option<(Handle, Identity)> {
    // Access denial is routine on the sampling path. Avoid formatting an
    // error for each restricted process. Actions still report full errors.
    let h = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let (born, critical) = h.info().ok()?;
    let (mut mask, mut allowed) = (0, 0);
    let affinity = unsafe { GetProcessAffinityMask(h.0, &mut mask, &mut allowed) }
        .ok()
        .map(|_| (mask, allowed));
    let id = Identity {
        born,
        critical,
        affinity,
        priority: unsafe { GetPriorityClass(h.0) },
    };
    Some((h, id))
}

// Freeze the reviewed membership at confirmation time. An older process cannot
// be a child of a newer owner of the same parent PID.
pub fn tree(root: &Process, all: &[Process]) -> Vec<Process> {
    let mut seen = HashSet::from([root.key.pid]);
    let mut result = vec![root.clone()];
    let mut i = 0;
    while i < result.len() {
        let Key { pid, born } = result[i].key;
        for p in all {
            if p.parent == Some(pid)
                && (p.key.born == 0 || p.key.born >= born)
                && seen.insert(p.key.pid)
            {
                result.push(p.clone());
            }
        }
        i += 1;
    }
    result.reverse();
    result
}

pub enum Action {
    End(Vec<Process>),
    Priority(Process, usize),
    Affinity(Process, usize),
    Service(String, services::Operation),
    Startup(Startup),
}

impl Action {
    fn run(self) -> Result<String, String> {
        match self {
            Self::Startup(item) => startup::toggle(item),
            Self::Service(name, op) => services::change(name, op),
            Self::Priority(p, index) => {
                let h = Handle::checked(&p, PROCESS_SET_INFORMATION)?;
                let (label, class) = PRIORITIES.get(index).ok_or("Unknown priority")?;
                unsafe { SetPriorityClass(h.0, *class) }.map_err(explain)?;
                Ok(format!("{} priority changed to {label}.", p.name))
            }
            Self::Affinity(p, mask) => {
                let h = Handle::checked(&p, PROCESS_SET_INFORMATION)?;
                let mut current = 0;
                let mut system = 0;
                unsafe { GetProcessAffinityMask(h.0, &mut current, &mut system) }
                    .map_err(explain)?;
                if mask == 0 || mask & !system != 0 {
                    return Err("Choose at least one available CPU.".into());
                }
                unsafe { SetProcessAffinityMask(h.0, mask) }.map_err(explain)?;
                Ok(format!("CPU affinity updated for {}.", p.name))
            }
            Self::End(targets) => {
                // Preflight the entire set and pin the identities with handles.
                let handles = targets
                    .iter()
                    .map(|p| {
                        Handle::checked(p, PROCESS_TERMINATE)
                            .map_err(|e| format!("{} ({}): {e}", p.name, p.key.pid))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                for (i, h) in handles.iter().enumerate() {
                    unsafe { TerminateProcess(h.0, 1) }
                        .map_err(|e| format!("{i} ended. {}: {}", targets[i].name, explain(e)))?;
                }
                Ok(format!(
                    "Termination requested for {} process(es).",
                    handles.len()
                ))
            }
        }
    }
}

pub fn worker(
    wake: impl Fn() + Send + 'static,
) -> (mpsc::Sender<Action>, mpsc::Receiver<Result<String, String>>) {
    let (tx, rx) = mpsc::channel::<Action>();
    let (out, results) = mpsc::channel();
    std::thread::spawn(move || {
        for action in rx {
            if out.send(action.run()).is_err() {
                break;
            }
            wake();
        }
    });
    (tx, results)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn proc(pid: u32, parent: u32, born: u64) -> Process {
        Process {
            key: Key { pid, born },
            parent: Some(parent),
            ..Default::default()
        }
    }
    #[test]
    fn children_first_skips_reused_pids_and_cycles() {
        let root = proc(10, 12, 100);
        let all = [
            root.clone(),
            proc(11, 10, 100),
            proc(12, 11, 100),
            proc(13, 10, 90),
        ];
        assert_eq!(
            tree(&root, &all)
                .iter()
                .map(|p| p.key.pid)
                .collect::<Vec<_>>(),
            [12, 11, 10]
        );
    }
    #[test]
    fn blocks_critical_and_self() {
        assert!(protected(900, "CSRSS.EXE"));
        assert!(protected(std::process::id(), "anything"));
        assert!(protected(4, ""));
        assert!(!protected(std::process::id() + 1, "sample.exe"));
    }
}
