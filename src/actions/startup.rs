use super::explain;
use crate::data::startup::*;
use windows::{
    Win32::System::{Registry::*, SystemInformation::GetSystemTimeAsFileTime},
    core::HSTRING,
};

fn toggled(state: u8, now: u64) -> [u8; 12] {
    let mut value = [0; 12];
    value[0] = state ^ 1;
    if value[0] & 1 != 0 {
        value[4..].copy_from_slice(&now.to_le_bytes())
    }
    value
}
pub fn toggle(item: Startup) -> Result<String, String> {
    let state = item
        .state
        .ok_or("Unrecognized startup state. No changes made.")?;
    if !group(item.machine, item.source)?.contains(&item) {
        return Err("Startup item changed or vanished. Refresh and try again.".into());
    }
    let mut key = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            hive(item.machine),
            &approval_path(item.source),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        )
        .ok()
        .map_err(explain)?;
        let key = RegKey(key);
        let ft = GetSystemTimeAsFileTime();
        let value = toggled(
            state,
            (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64,
        );
        RegSetValueExW(
            key.0,
            &HSTRING::from(&item.name),
            None,
            REG_BINARY,
            Some(&value),
        )
        .ok()
        .map_err(explain)?;
    }
    Ok(format!(
        "{} {} for future sign-ins.",
        item.name,
        if state & 1 == 0 {
            "disabled"
        } else {
            "enabled"
        }
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_preserves_family_and_clears_timestamp_on_enable() {
        for initial in [2, 6] {
            let disabled = toggled(initial, 123);
            assert_eq!(disabled[0], initial + 1);
            assert_eq!(disabled[4], 123);
            assert_eq!(toggled(disabled[0], 456)[4..], [0; 8]);
        }
    }
}
