use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use engine::transfer::{self, MAX_MESSAGE_BYTES};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{PCWSTR, PWSTR, w};

pub const CONTROLLER_CLASS: PCWSTR = w!("TypingSuggestionsController");
const REPLY_TIMEOUT_MS: u32 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Add,
    Learn,
    Forget,
    ShowSettings,
}

impl Command {
    const ALL: [Self; 4] = [Self::Add, Self::Learn, Self::Forget, Self::ShowSettings];

    fn code(self) -> usize {
        match self {
            Self::Add => 0x5453_0001,
            Self::Learn => 0x5453_0002,
            Self::Forget => 0x5453_0003,
            Self::ShowSettings => 0x5453_0004,
        }
    }

    fn from_code(code: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.code() == code)
    }
}

#[derive(Debug)]
pub struct Request {
    pub command: Command,
    pub entries: Vec<String>,
}

pub fn running_app() -> Option<HWND> {
    let own_exe = std::env::current_exe().ok()?;
    let mut after: Option<HWND> = None;
    loop {
        let window =
            unsafe { FindWindowExW(None, after, CONTROLLER_CLASS, PCWSTR::null()) }.ok()?;
        if window.is_invalid() {
            return None;
        }
        if owner_image(window).is_some_and(|image| same_file(&image, &own_exe)) {
            return Some(window);
        }
        log::warn!("ignoring a controller window that belongs to another program");
        after = Some(window);
    }
}

fn owner_image(window: HWND) -> Option<PathBuf> {
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    if process_id == 0 {
        return None;
    }
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }.ok()?;
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    queried.ok()?;
    buffer.truncate(length as usize);
    Some(PathBuf::from(OsString::from_wide(&buffer)))
}

fn same_file(left: &Path, right: &Path) -> bool {
    let canonical = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    canonical(left)
        .to_string_lossy()
        .eq_ignore_ascii_case(&canonical(right).to_string_lossy())
}

pub fn send(window: HWND, command: Command, entries: &[String]) -> Option<usize> {
    let batches = transfer::batches(entries, MAX_MESSAGE_BYTES);
    if batches.is_empty() {
        return send_one(window, command, &[]);
    }
    batches.iter().try_fold(0usize, |total, batch| {
        Some(total + send_one(window, command, batch)?)
    })
}

fn send_one(window: HWND, command: Command, entries: &[String]) -> Option<usize> {
    let payload = entries.join("\0");
    let data = COPYDATASTRUCT {
        dwData: command.code(),
        cbData: u32::try_from(payload.len()).ok()?,
        lpData: payload.as_ptr().cast_mut().cast::<c_void>(),
    };
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    if process_id != 0 {
        let _ = unsafe { AllowSetForegroundWindow(process_id) };
    }
    let mut result = 0usize;
    let delivered = unsafe {
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(std::ptr::from_ref(&data) as isize),
            SMTO_ABORTIFHUNG,
            REPLY_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    if delivered.0 == 0 {
        return None;
    }
    result.checked_sub(1)
}

pub fn reply(count: usize) -> LRESULT {
    LRESULT(isize::try_from(count.saturating_add(1)).unwrap_or(isize::MAX))
}

pub unsafe fn decode(lparam: LPARAM) -> Option<Request> {
    let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }?;
    let command = Command::from_code(data.dwData)?;
    if data.cbData as usize > MAX_MESSAGE_BYTES {
        log::warn!("ignored an oversized command of {} bytes", data.cbData);
        return None;
    }
    let bytes = if data.cbData == 0 || data.lpData.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) }
    };
    let text = std::str::from_utf8(bytes).ok()?;
    let entries: Vec<String> = if text.is_empty() {
        Vec::new()
    } else {
        text.split('\0').map(str::to_owned).collect()
    };
    if !transfer::fits_in_one_message(bytes.len(), entries.len()) {
        log::warn!("ignored a command with {} entries", entries.len());
        return None;
    }
    Some(Request { command, entries })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(command: Command, payload: &[u8], claimed_bytes: u32) -> COPYDATASTRUCT {
        COPYDATASTRUCT {
            dwData: command.code(),
            cbData: claimed_bytes,
            lpData: payload.as_ptr().cast_mut().cast::<c_void>(),
        }
    }

    fn decode_message(data: &COPYDATASTRUCT) -> Option<Request> {
        unsafe { decode(LPARAM(std::ptr::from_ref(data) as isize)) }
    }

    #[test]
    fn decodes_entries_of_a_known_command() {
        let payload = b"hello\0best regards";
        let request = decode_message(&message(Command::Add, payload, payload.len() as u32))
            .expect("a valid request");
        assert_eq!(request.command, Command::Add);
        assert_eq!(request.entries, vec!["hello", "best regards"]);
    }

    #[test]
    fn rejects_unknown_commands_invalid_text_and_oversized_payloads() {
        let mut unknown = message(Command::Add, b"x", 1);
        unknown.dwData = 0x5453_00ff;
        assert!(decode_message(&unknown).is_none());
        let invalid = [0xffu8, 0xfe];
        assert!(decode_message(&message(Command::Learn, &invalid, 2)).is_none());
        let oversized = message(Command::Learn, &[], (MAX_MESSAGE_BYTES + 1) as u32);
        assert!(decode_message(&oversized).is_none());
        let too_many = "\0".repeat(transfer::MAX_MESSAGE_ENTRIES + 1);
        assert!(
            decode_message(&message(
                Command::Forget,
                too_many.as_bytes(),
                too_many.len() as u32
            ))
            .is_none()
        );
    }

    #[test]
    fn compares_executable_paths_case_insensitively() {
        let own = std::env::current_exe().unwrap();
        let shouted = PathBuf::from(own.to_string_lossy().to_uppercase());
        assert!(same_file(&own, &shouted));
        assert!(!same_file(&own, &own.with_file_name("impostor.exe")));
    }
}
