use crate::actions::explain;
use windows::{Win32::System::RemoteDesktop::*, core::PWSTR};

#[derive(Default, Clone)]
pub struct Session {
    pub name: String,
    pub id: u32,
    pub state: &'static str,
}

fn query(id: u32, field: WTS_INFO_CLASS) -> Result<String, String> {
    let mut p = PWSTR::null();
    let mut bytes = 0;
    unsafe {
        WTSQuerySessionInformationW(None, id, field, &mut p, &mut bytes).map_err(explain)?;
        if p.is_null() {
            return Ok(String::new());
        }
        let text = p.to_string().unwrap_or_default();
        WTSFreeMemory(p.0.cast());
        Ok(text)
    }
}
pub fn list() -> Result<Vec<Session>, String> {
    let mut entries = std::ptr::null_mut();
    let mut count = 0;
    let mut users = vec![];
    unsafe {
        WTSEnumerateSessionsW(None, 0, 1, &mut entries, &mut count).map_err(explain)?;
        if entries.is_null() {
            return Ok(users);
        }
        for session in std::slice::from_raw_parts(entries, count as usize) {
            let id = session.SessionId;
            if id == 0 || session.State == WTSListen {
                continue;
            }
            let name = match query(id, WTSUserName) {
                Ok(n) if n.is_empty() => continue,
                Ok(n) => n,
                Err(_) => "Restricted session".into(),
            };
            let state = match session.State.0 {
                0 => "Active",
                1 => "Connected",
                4 => "Disconnected",
                5 => "Idle",
                _ => "Other",
            };
            users.push(Session { name, id, state });
        }
        WTSFreeMemory(entries.cast());
    }
    Ok(users)
}
