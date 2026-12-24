use crate::actions::explain;
use windows::{
    Win32::{Foundation::ERROR_MORE_DATA, System::Services::*},
    core::PCWSTR,
};

#[derive(Clone, Default, Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    pub state: &'static str,
    pub pid: u32,
    pub stoppable: bool,
    pub stopped: bool,
}

pub struct ScHandle(pub SC_HANDLE);
impl Drop for ScHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}
pub fn manager(rights: u32) -> Result<ScHandle, String> {
    unsafe { OpenSCManagerW(None, None, rights) }
        .map(ScHandle)
        .map_err(explain)
}

pub fn list() -> Result<Vec<Service>, String> {
    let scm = manager(SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut services = vec![];
    let mut resume = 0;
    // Use an aligned buffer for both the records and the trailing UTF-16 strings.
    // Typical machines fit in 64 KiB. On larger installations the service
    // manager returns a resume index, so reuse the same page for each batch.
    let mut storage = vec![0u64; 8192];
    loop {
        let mut needed = 0;
        let mut count = 0;
        unsafe {
            let buffer = std::slice::from_raw_parts_mut(
                storage.as_mut_ptr().cast::<u8>(),
                storage.len() * 8,
            );
            let result = EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(buffer),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            );
            if let Err(e) = &result
                && e.code() == ERROR_MORE_DATA.to_hresult()
                && count == 0
                && storage.len() < 32768
            {
                storage.resize(32768, 0);
                continue;
            }
            if let Err(e) = &result
                && (e.code() != ERROR_MORE_DATA.to_hresult() || count == 0)
            {
                return Err(explain(e.clone()));
            }
            let entries = std::slice::from_raw_parts(
                storage.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            );
            services.reserve(count as usize);
            for entry in entries {
                let s = entry.ServiceStatusProcess;
                services.push(Service {
                    name: entry
                        .lpServiceName
                        .to_string()
                        .map_err(|_| "Invalid service name")?,
                    display: entry.lpDisplayName.to_string().unwrap_or_default(),
                    pid: s.dwProcessId,
                    stoppable: s.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0
                        && matches!(s.dwCurrentState, SERVICE_RUNNING | SERVICE_PAUSED),
                    stopped: s.dwCurrentState == SERVICE_STOPPED,
                    state: match s.dwCurrentState {
                        SERVICE_RUNNING => "Running",
                        SERVICE_STOPPED => "Stopped",
                        SERVICE_START_PENDING => "Starting",
                        SERVICE_STOP_PENDING => "Stopping",
                        SERVICE_PAUSED => "Paused",
                        SERVICE_PAUSE_PENDING => "Pausing",
                        SERVICE_CONTINUE_PENDING => "Resuming",
                        _ => "Unknown",
                    },
                });
            }
            if result.is_ok() {
                break;
            }
        }
    }
    services.sort_by_cached_key(|s| s.name.to_lowercase());
    Ok(services)
}
