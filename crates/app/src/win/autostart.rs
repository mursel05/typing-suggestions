use std::ffi::c_void;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, w};

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE_NAME: PCWSTR = w!("TypingSuggestions");

fn legacy_command_line() -> anyhow::Result<String> {
    let exe = std::env::current_exe()?;
    Ok(format!("\"{}\"", exe.display()))
}

fn command_line() -> anyhow::Result<String> {
    Ok(format!("{} --background", legacy_command_line()?))
}

fn registered_command() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            VALUE_NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let units = (size as usize / 2).min(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..units]);
    Some(text.trim_end_matches('\0').to_owned())
}

fn registered_matches(command: anyhow::Result<String>) -> bool {
    match (registered_command(), command) {
        (Some(registered), Ok(expected)) => registered.eq_ignore_ascii_case(&expected),
        _ => false,
    }
}

pub fn is_enabled() -> bool {
    registered_matches(command_line()) || registered_matches(legacy_command_line())
}

pub fn upgrade_legacy() {
    if registered_matches(legacy_command_line())
        && let Err(error) = set_enabled(true)
    {
        log::warn!("could not update the start with Windows entry: {error}");
    }
}

pub fn set_enabled(enabled: bool) -> anyhow::Result<()> {
    let status = if enabled {
        let command = HSTRING::from(command_line()?);
        let bytes = (command.len() + 1) * 2;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                VALUE_NAME,
                REG_SZ.0,
                Some(command.as_ptr().cast::<c_void>()),
                bytes as u32,
            )
        }
    } else {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE_NAME) } {
            ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
            status => status,
        }
    };
    status.ok()?;
    Ok(())
}
