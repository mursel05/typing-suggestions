use std::mem::{size_of_val, transmute};

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{PCSTR, w};

const FIRST_SUPPORTED_BUILD: u32 = 18362;
const SET_PREFERRED_APP_MODE_ORDINAL: usize = 135;
const FLUSH_MENU_THEMES_ORDINAL: usize = 136;
const FOLLOW_APP_THEME: i32 = 1;

type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
type FlushMenuThemes = unsafe extern "system" fn();

pub fn follow_app_theme() {
    if windows_build().is_none_or(|build| build < FIRST_SUPPORTED_BUILD) {
        return;
    }
    let Ok(uxtheme) =
        (unsafe { LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) })
    else {
        return;
    };
    let export = |ordinal: usize| unsafe { GetProcAddress(uxtheme, PCSTR(ordinal as *const u8)) };
    let (Some(set_mode), Some(flush)) = (
        export(SET_PREFERRED_APP_MODE_ORDINAL),
        export(FLUSH_MENU_THEMES_ORDINAL),
    ) else {
        return;
    };
    unsafe {
        let set_mode: SetPreferredAppMode = transmute(set_mode);
        let flush: FlushMenuThemes = transmute(flush);
        set_mode(FOLLOW_APP_THEME);
        flush();
    }
}

fn windows_build() -> Option<u32> {
    let mut buffer = [0u16; 16];
    let mut size = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer);
    text.trim_end_matches('\0').parse().ok()
}
