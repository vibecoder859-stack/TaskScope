//! One kernel snapshot for process counters, parents, sessions and birth times.
//! Never cache a process handle or authorize an action using the snapshot alone.
use super::{Key, Process, Snapshot, performance::Counter};
use crate::actions::{self, Handle};
use ntapi::{
    ntexapi::{
        NtQuerySystemInformation, SYSTEM_PROCESS_INFORMATION as Record, SystemProcessInformation,
    },
    ntpsapi::{NtQueryInformationProcess, ProcessCommandLineInformation},
};
use std::{collections::HashMap, mem::offset_of, sync::Arc};
use windows::{
    Win32::{
        Foundation::{FILETIME, HANDLE, HLOCAL, LocalFree, STATUS_INFO_LENGTH_MISMATCH},
        Security::{Authorization::ConvertSidToStringSidW, *},
        System::{
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::*,
        },
        UI::Shell::CommandLineToArgvW,
    },
    core::{PCWSTR, PWSTR},
};

#[derive(Default)]
struct Cached {
    name: Arc<str>,
    path: Arc<str>,
    command: Arc<str>,
    user: Arc<str>,
    ticks: u64,
    seen: bool,
}

#[derive(Default)]
pub(super) struct Sampler {
    storage: Vec<u64>,
    metadata: HashMap<Key, Cached>,
    users: HashMap<String, Arc<str>>,
    times: Option<(u64, u64)>,
    group_counter: Option<Counter>,
    last_sample: Option<std::time::Instant>,
}

fn filetime(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

#[test]
fn counters_match_independent_windows_queries() {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    fn read() -> (u64, u64, u64, u64) {
        unsafe {
            let h = GetCurrentProcess();
            let mut io = IO_COUNTERS::default();
            GetProcessIoCounters(h, &mut io).unwrap();
            let mut mem = PROCESS_MEMORY_COUNTERS::default();
            GetProcessMemoryInfo(h, &mut mem, size_of::<PROCESS_MEMORY_COUNTERS>() as u32).unwrap();
            let [mut born, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
            GetProcessTimes(h, &mut born, &mut exit, &mut kernel, &mut user).unwrap();
            (
                filetime(born),
                (filetime(kernel) + filetime(user)) / 10000,
                io.ReadTransferCount,
                io.WriteTransferCount,
            )
        }
    }
    let mut sampler = Sampler::default();
    let first = sampler.sample().unwrap();
    let me = first
        .processes
        .iter()
        .find(|p| p.key.pid == std::process::id())
        .unwrap();
    let start = read();
    let next = sampler.sample().unwrap();
    let end = read();
    let p = next.processes.iter().find(|p| p.key == me.key).unwrap();
    assert_eq!(start.0, p.key.born);
    assert!((start.1..=end.1).contains(&p.counters[0]));
    assert!((start.2..=end.2).contains(&p.counters[1]));
    assert!((start.3..=end.3).contains(&p.counters[2]));
    assert!(p.memory > 0 && p.memory <= next.total);
    assert!(Arc::ptr_eq(&p.command, &me.command));
    assert!(Arc::ptr_eq(&p.path, &me.path));
    assert!(Arc::ptr_eq(&p.name, &me.name));
}

fn times() -> Option<(u64, u64)> {
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((filetime(kernel) + filetime(user), filetime(idle)))
}

impl Sampler {
    fn query(&mut self) -> Result<usize, String> {
        loop {
            let mut needed = 0;
            let size = u32::try_from(self.storage.len() * 8)
                .map_err(|_| "Process information too large")?;
            // u64 storage gives the native records their required alignment.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.storage.as_mut_ptr().cast(),
                    size,
                    &mut needed,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH.0 {
                let len = (needed as usize).max(size as usize) + 32768;
                self.storage
                    .try_reserve_exact(len.div_ceil(8) - self.storage.len())
                    .map_err(|e| e.to_string())?;
                self.storage.resize(len.div_ceil(8), 0);
                continue;
            }
            if status < 0 || needed > size {
                return Err(format!("Process snapshot failed ({status:#x})"));
            }
            return Ok(needed as usize);
        }
    }

    pub(super) fn sample(&mut self) -> Result<Snapshot, String> {
        let size = self.query()?;
        let (capacity, cpu) = self.cpu_interval();
        let mut ram = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe { GlobalMemoryStatusEx(&mut ram) }.map_err(actions::explain)?;
        self.parse(size, capacity, cpu, ram)
    }

    fn cpu_interval(&mut self) -> (Option<u64>, Option<f32>) {
        // GetSystemTimes covers only the caller's group on large machines.
        // There, use the all-group PDH average and normalize process time
        // by the elapsed capacity of every active logical processor.
        if unsafe { GetActiveProcessorGroupCount() } > 1 {
            if self.group_counter.is_none() {
                self.group_counter = Counter::new(windows::core::w!(
                    r"\Processor Information(_Total)\% Processor Time"
                ));
            }
            let now = std::time::Instant::now();
            let cores = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
            let capacity = self
                .last_sample
                .replace(now)
                .map(|prev| ((now - prev).as_secs_f64() * 10_000_000. * cores as f64) as u64)
                .filter(|&n| n > 0);
            let cpu = self
                .group_counter
                .as_ref()
                .and_then(Counter::rate)
                .map(|v| v.clamp(0., 100.));
            return (capacity, cpu);
        }
        let time = times();
        let delta = time
            .zip(self.times)
            .and_then(|((total, idle), (old, old_idle))| {
                Some((total.checked_sub(old)?, idle.checked_sub(old_idle)?))
            })
            .filter(|v| v.0 != 0);
        self.times = time;
        (
            delta.map(|d| d.0),
            delta.map(|(total, idle)| 100. * total.saturating_sub(idle) as f32 / total as f32),
        )
    }

    fn parse(
        &mut self,
        size: usize,
        capacity: Option<u64>,
        cpu: Option<f32>,
        ram: MEMORYSTATUSEX,
    ) -> Result<Snapshot, String> {
        let mut processes = Vec::with_capacity(self.metadata.len() + 8);
        let mut offset = 0usize;
        let base = self.storage.as_ptr().cast::<u8>();
        loop {
            // The last member is a variable-length thread array. Never form
            // a reference to the entire struct for a zero-thread record.
            if offset + offset_of!(Record, Threads) > size
                || !offset.is_multiple_of(align_of::<Record>())
            {
                return Err("Truncated process record".into());
            }
            let rec = unsafe { base.add(offset).cast::<Record>() };
            let (pid, parent, created, session, memory, ticks, read, written, image, next) = unsafe {
                (
                    (*rec).UniqueProcessId as usize as u32,
                    (*rec).InheritedFromUniqueProcessId as usize as u32,
                    *(*rec).CreateTime.QuadPart() as u64,
                    (*rec).SessionId,
                    (*rec).WorkingSetSize as u64,
                    (*(*rec).UserTime.QuadPart() as u64)
                        .saturating_add(*(*rec).KernelTime.QuadPart() as u64),
                    *(*rec).ReadTransferCount.QuadPart() as u64,
                    *(*rec).WriteTransferCount.QuadPart() as u64,
                    (*rec).ImageName,
                    (*rec).NextEntryOffset as usize,
                )
            };
            let entry = self.metadata.entry(Key { pid, born: created });
            let first = matches!(entry, std::collections::hash_map::Entry::Vacant(_));
            let meta = entry.or_default();
            meta.seen = true;
            if first {
                let bytes = image.Length as usize;
                let start = (image.Buffer as usize).wrapping_sub(base as usize);
                meta.name = if bytes > 0
                    && start.is_multiple_of(2)
                    && start <= size
                    && bytes <= size - start
                {
                    let name = unsafe {
                        std::slice::from_raw_parts(base.add(start).cast::<u16>(), bytes / 2)
                    };
                    String::from_utf16_lossy(name).into()
                } else if pid == 0 {
                    "[System Process]".into()
                } else {
                    format!("Process {pid}").into()
                };
            }
            let cpu = match capacity {
                Some(total) if pid != 0 && !first => {
                    (100. * ticks.saturating_sub(meta.ticks) as f64 / total as f64).min(100.) as f32
                }
                _ => 0.,
            };
            meta.ticks = ticks;
            let mut id = actions::Identity::default();
            if let Some((handle, live)) = actions::identity(pid)
                && live.born == created
                && created != 0
            {
                id = live;
                if meta.path.is_empty() {
                    meta.path = image_path(handle.0);
                }
                if meta.command.is_empty() {
                    meta.command = command(handle.0);
                }
                if meta.user.is_empty() {
                    meta.user = account(handle.0, &mut self.users).unwrap_or_default();
                }
            }
            processes.push(Process {
                key: Key { pid, born: id.born },
                counter_birth: created,
                parent: (parent != 0).then_some(parent),
                critical: id.critical || actions::protected(pid, &meta.name),
                session: Some(session),
                name: meta.name.clone(),
                user: meta.user.clone(),
                path: meta.path.clone(),
                command: meta.command.clone(),
                priority: id.priority,
                affinity: id.affinity,
                cpu,
                memory,
                disk: 0,
                counters: [ticks / 10000, read, written],
            });
            if next == 0 {
                break;
            }
            if next < offset_of!(Record, Threads) || next > size - offset {
                return Err("Invalid process record".into());
            }
            offset += next;
        }
        self.metadata.retain(|_, m| std::mem::take(&mut m.seen));
        self.users.retain(|_, user| Arc::strong_count(user) > 1);
        Ok(Snapshot {
            processes,
            cpu,
            total: ram.ullTotalPhys,
            memory: ram.ullTotalPhys.saturating_sub(ram.ullAvailPhys),
            ..Default::default()
        })
    }
}

fn image_path(handle: HANDLE) -> Arc<str> {
    let mut path = vec![0u16; 512];
    loop {
        let mut len = path.len() as u32;
        match unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(path.as_mut_ptr()),
                &mut len,
            )
        } {
            Ok(()) => return String::from_utf16_lossy(&path[..len as usize]).into(),
            Err(e)
                if e.code()
                    == windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER.to_hresult()
                    && path.len() < 32768 =>
            {
                path.resize(32768, 0)
            }
            _ => return Arc::default(),
        }
    }
}

fn command(handle: HANDLE) -> Arc<str> {
    let mut needed = 0;
    unsafe {
        NtQueryInformationProcess(
            handle.0.cast(),
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
        if !(16..=131072).contains(&needed) {
            return Arc::default();
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8) + 1];
        if NtQueryInformationProcess(
            handle.0.cast(),
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        ) < 0
        {
            return Arc::default();
        }
        // Native UNICODE_STRING on 64-bit Windows. Validate the byte span and
        // supply our own NUL before calling the Windows argument parser.
        let len = (buf[0] as u16) as usize;
        let start = (buf[1] as usize).wrapping_sub(buf.as_ptr() as usize);
        if len == 0
            || !len.is_multiple_of(2)
            || !start.is_multiple_of(2)
            || start < 16
            || start
                .checked_add(len + 2)
                .is_none_or(|end| end > buf.len() * 8)
        {
            return Arc::default();
        }
        let ptr = buf.as_mut_ptr().cast::<u16>().add(start / 2);
        *ptr.add(len / 2) = 0;
        let mut count = 0;
        let argv = CommandLineToArgvW(PCWSTR(ptr), &mut count);
        if argv.is_null() {
            return Arc::default();
        }
        let mut line = String::with_capacity(len / 2);
        for (i, arg) in std::slice::from_raw_parts(argv, count as usize)
            .iter()
            .enumerate()
        {
            if i > 0 {
                line.push(' ');
            }
            let text = String::from_utf16_lossy(arg.as_wide());
            let quote = text.is_empty() || text.contains(char::is_whitespace);
            if quote {
                line.push('"');
            }
            line.push_str(&text);
            if quote {
                line.push('"');
            }
        }
        LocalFree(Some(HLOCAL(argv.cast())));
        line.into()
    }
}

fn account(handle: HANDLE, cache: &mut HashMap<String, Arc<str>>) -> Option<Arc<str>> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(handle, TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        let mut buffer = [0u64; 32];
        let mut len = 0;
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut len,
        )
        .ok()?;
        let sid = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(sid, &mut text).ok()?;
        let key = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        let key = key.ok()?;
        if let Some(name) = cache.get(&key) {
            return Some(name.clone());
        }
        let mut name = [0u16; 256];
        let mut domain = [0u16; 256];
        let (mut n, mut d) = (256, 256);
        let user: Arc<str> = if LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut n,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut d,
            &mut SID_NAME_USE::default(),
        )
        .is_ok()
        {
            String::from_utf16_lossy(&name[..n as usize]).into()
        } else {
            key.as_str().into()
        };
        cache.insert(key, user.clone());
        Some(user)
    }
}
