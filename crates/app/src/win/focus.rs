use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, GWL_STYLE, GetClassNameW, GetWindowLongPtrW, GetWindowThreadProcessId,
};
use windows::core::PWSTR;

pub fn process_path(window: HWND) -> Option<String> {
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    if process_id == 0 {
        return None;
    }
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }.ok()?;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(process) };
    result.ok()?;
    Some(String::from_utf16_lossy(&buffer[..length as usize]))
}

pub fn is_win32_password_edit(window: HWND) -> bool {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut class) };
    if length <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&class[..length as usize]);
    if !name.eq_ignore_ascii_case("Edit") && !name.to_ascii_lowercase().contains("edit") {
        return false;
    }
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) };
    style & ES_PASSWORD as isize != 0
}

pub struct Automation {
    client: IUIAutomation,
}

impl Automation {
    pub fn new() -> windows::core::Result<Self> {
        let client = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self { client })
    }

    pub fn focused_is_password(&self) -> windows::core::Result<bool> {
        unsafe {
            let element = self.client.GetFocusedElement()?;
            Ok(element.CurrentIsPassword()?.as_bool())
        }
    }
}
