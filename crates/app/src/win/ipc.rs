use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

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
    unsafe { FindWindowW(CONTROLLER_CLASS, PCWSTR::null()) }
        .ok()
        .filter(|window| !window.is_invalid())
}

pub fn send(window: HWND, command: Command, entries: &[String]) -> Option<usize> {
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
    let bytes = if data.cbData == 0 || data.lpData.is_null() {
        &[][..]
    } else {
        unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) }
    };
    let text = std::str::from_utf8(bytes).ok()?;
    let entries = if text.is_empty() {
        Vec::new()
    } else {
        text.split('\0').map(str::to_owned).collect()
    };
    Some(Request { command, entries })
}
