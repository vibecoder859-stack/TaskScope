use crate::actions::explain;
use windows::{
    Win32::{
        Foundation::{
            ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND,
        },
        System::Registry::*,
        UI::Shell::*,
    },
    core::{HSTRING, PWSTR},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Run,
    Run32,
    Folder,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    pub machine: bool,
    pub source: Source,
    pub name: String,
    pub command: String,
    pub state: Option<u8>,
}
impl Startup {
    pub fn scope(&self) -> &'static str {
        if self.machine {
            "All users"
        } else {
            "Current user"
        }
    }
    pub fn enabled(&self) -> Option<bool> {
        self.state.map(|v| v & 1 == 0)
    }
    pub fn source_name(&self) -> &'static str {
        match self.source {
            Source::Run => "Run",
            Source::Run32 => "Run32",
            Source::Folder => "Startup folder",
        }
    }
}
pub fn hive(machine: bool) -> HKEY {
    if machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    }
}
pub fn approval_path(source: Source) -> HSTRING {
    let sub = match source {
        Source::Run => "Run",
        Source::Run32 => "Run32",
        Source::Folder => "StartupFolder",
    };
    HSTRING::from(format!(
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{sub}"
    ))
}

pub struct RegKey(pub HKEY);
impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
fn open(machine: bool, path: &HSTRING, view: REG_SAM_FLAGS) -> Result<Option<RegKey>, String> {
    let mut key = HKEY::default();
    let status =
        unsafe { RegOpenKeyExW(hive(machine), path, None, KEY_QUERY_VALUE | view, &mut key) };
    if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    status.ok().map_err(explain)?;
    Ok(Some(RegKey(key)))
}

fn approval(key: Option<&RegKey>, name: &str) -> Option<u8> {
    let Some(key) = key else { return Some(2) };
    let mut bytes = [0u8; 12];
    let mut size = 12;
    let mut ty = REG_VALUE_TYPE::default();
    let result = unsafe {
        RegQueryValueExW(
            key.0,
            &HSTRING::from(name),
            None,
            Some(&mut ty),
            Some(bytes.as_mut_ptr()),
            Some(&mut size),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Some(2);
    }
    if result.is_err() || ty != REG_BINARY || size != 12 || bytes[1..4] != [0; 3] {
        return None;
    }
    match bytes[0] {
        v @ (2 | 3 | 6 | 7) => Some(v),
        _ => None,
    }
}

fn run(machine: bool, source: Source) -> Result<Vec<(String, String)>, String> {
    let view = if source == Source::Run32 {
        KEY_WOW64_32KEY
    } else {
        KEY_WOW64_64KEY
    };
    let Some(key) = open(
        machine,
        &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Run"),
        view,
    )?
    else {
        return Ok(vec![]);
    };
    let mut rows = vec![];
    // Size buffers for the actual key. Keep the old full-size fallback for
    // concurrent writes or when querying key metadata is denied.
    let (mut chars, mut bytes) = (0, 0);
    let info = unsafe {
        RegQueryInfoKeyW(
            key.0,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut chars),
            Some(&mut bytes),
            None,
            None,
        )
    };
    if info.is_err() {
        chars = 16383;
        bytes = 65536;
    }
    let mut name = vec![0u16; (chars as usize + 1).clamp(64, 16384)];
    let mut data = vec![0u16; (bytes as usize).div_ceil(2).clamp(256, 32768)];
    for i in 0.. {
        let mut len;
        let mut size;
        let mut ty = 0;
        let status = loop {
            len = name.len() as u32;
            size = (data.len() * 2) as u32;
            let code = unsafe {
                RegEnumValueW(
                    key.0,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    Some(&mut ty),
                    Some(data.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            if code != ERROR_MORE_DATA || (name.len() == 16384 && data.len() == 32768) {
                break code;
            }
            name.resize(16384, 0);
            data.resize(32768, 0);
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status == ERROR_MORE_DATA {
            continue;
        }
        status.ok().map_err(explain)?;
        if len == 0 || (ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0) {
            continue;
        }
        let Ok(name) = String::from_utf16(&name[..len as usize]) else {
            continue;
        };
        let command = String::from_utf16_lossy(&data[..size as usize / 2])
            .trim_end_matches('\0')
            .to_string();
        rows.push((name, command));
    }
    Ok(rows)
}
fn folder(machine: bool) -> Result<Vec<(String, String)>, String> {
    let mut path = [0; 260];
    unsafe {
        SHGetFolderPathW(
            None,
            if machine {
                CSIDL_COMMON_STARTUP
            } else {
                CSIDL_STARTUP
            } as i32,
            None,
            0,
            &mut path,
        )
    }
    .map_err(explain)?;
    let path =
        String::from_utf16_lossy(&path[..path.iter().position(|&v| v == 0).unwrap_or(path.len())]);
    let dir = match std::fs::read_dir(path) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.to_string()),
    };
    let mut result = vec![];
    for file in dir.flatten() {
        let Ok(name) = file.file_name().into_string() else {
            continue;
        };
        if name.eq_ignore_ascii_case("desktop.ini") || !file.path().is_file() {
            continue;
        }
        result.push((name, file.path().display().to_string()));
    }
    Ok(result)
}
pub fn group(machine: bool, source: Source) -> Result<Vec<Startup>, String> {
    let items = match source {
        Source::Folder => folder(machine)?,
        _ => run(machine, source)?,
    };
    let key = open(machine, &approval_path(source), KEY_WOW64_64KEY)?;
    Ok(items
        .into_iter()
        .map(|(name, command)| Startup {
            machine,
            source,
            state: approval(key.as_ref(), &name),
            name,
            command,
        })
        .collect())
}
pub fn list() -> (Vec<Startup>, Vec<String>) {
    let mut rows = vec![];
    let mut errors = vec![];
    for machine in [false, true] {
        for source in [Source::Run, Source::Run32, Source::Folder] {
            if !machine && source == Source::Run32 {
                continue;
            }
            match group(machine, source) {
                Ok(items) => rows.extend(items),
                Err(e) => errors.push(format!(
                    "{} {source:?}: {e}",
                    if machine { "All users" } else { "Current user" }
                )),
            }
        }
    }
    rows.sort_by_cached_key(|v| v.name.to_lowercase());
    (rows, errors)
}
