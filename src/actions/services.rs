use super::explain;
use crate::data::services::{ScHandle, manager};
use std::time::{Duration, Instant};
use windows::{Win32::System::Services::*, core::HSTRING};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Operation {
    Start,
    Stop,
    Restart,
}

fn wait(service: &ScHandle, wanted: SERVICE_STATUS_CURRENT_STATE) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let mut status = SERVICE_STATUS::default();
        unsafe { QueryServiceStatus(service.0, &mut status) }.map_err(explain)?;
        if status.dwCurrentState == wanted {
            return Ok(());
        }
        if wanted == SERVICE_RUNNING && status.dwCurrentState == SERVICE_STOPPED {
            return Err(format!(
                "Service stopped during startup (Windows exit code {}).",
                status.dwWin32ExitCode
            ));
        }
        if Instant::now() >= deadline {
            return Err("Timed out waiting for the service. Check its current state.".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

pub fn change(name: String, op: Operation) -> Result<String, String> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let rights = SERVICE_QUERY_STATUS
        | match op {
            Operation::Start => SERVICE_START,
            Operation::Stop => SERVICE_STOP,
            Operation::Restart => SERVICE_STOP | SERVICE_START,
        };
    let service =
        ScHandle(unsafe { OpenServiceW(scm.0, &HSTRING::from(&name), rights) }.map_err(explain)?);
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(service.0, &mut status) }.map_err(explain)?;
    if op != Operation::Start {
        if status.dwControlsAccepted & SERVICE_ACCEPT_STOP == 0 {
            return Err("Service can no longer be stopped.".into());
        }
        unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) }.map_err(explain)?;
        wait(&service, SERVICE_STOPPED)?;
    } else if status.dwCurrentState != SERVICE_STOPPED {
        return Err("Service state changed. Refresh and try again.".into());
    }
    if op != Operation::Stop {
        unsafe { StartServiceW(service.0, None) }
            .map_err(explain)
            .and_then(|_| wait(&service, SERVICE_RUNNING))
            .map_err(|e| format!("{name} failed to start. {e}"))?;
    }
    Ok(format!("{name} · {op:?} completed."))
}
