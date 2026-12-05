use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId, OBJID_CARET,
};
use windows::core::Interface;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaretRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl CaretRect {
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    fn is_usable(&self) -> bool {
        self.height() > 0 && !(self.left == 0 && self.top == 0)
    }
}

pub struct FocusInfo {
    pub focus: HWND,
    caret_window: HWND,
    caret: RECT,
}

pub fn focus_info(foreground: HWND) -> Option<FocusInfo> {
    let thread = unsafe { GetWindowThreadProcessId(foreground, None) };
    if thread == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(thread, &mut info) }.ok()?;
    let focus = if info.hwndFocus.is_invalid() {
        foreground
    } else {
        info.hwndFocus
    };
    Some(FocusInfo {
        focus,
        caret_window: info.hwndCaret,
        caret: info.rcCaret,
    })
}

pub fn locate(foreground: HWND) -> Option<CaretRect> {
    let info = focus_info(foreground)?;
    system_caret(&info).or_else(|| accessible_caret(info.focus))
}

fn system_caret(info: &FocusInfo) -> Option<CaretRect> {
    if info.caret_window.is_invalid() {
        return None;
    }
    let mut top_left = POINT {
        x: info.caret.left,
        y: info.caret.top,
    };
    let mut bottom_right = POINT {
        x: info.caret.right,
        y: info.caret.bottom,
    };
    unsafe {
        if !ClientToScreen(info.caret_window, &mut top_left).as_bool()
            || !ClientToScreen(info.caret_window, &mut bottom_right).as_bool()
        {
            return None;
        }
    }
    let rect = CaretRect {
        left: top_left.x,
        top: top_left.y,
        right: bottom_right.x,
        bottom: bottom_right.y,
    };
    rect.is_usable().then_some(rect)
}

fn accessible_caret(window: HWND) -> Option<CaretRect> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    unsafe {
        AccessibleObjectFromWindow(window, OBJID_CARET.0 as u32, &IAccessible::IID, &mut raw)
            .ok()?;
    }
    if raw.is_null() {
        return None;
    }
    let accessible = unsafe { IAccessible::from_raw(raw) };
    let (mut left, mut top, mut width, mut height) = (0, 0, 0, 0);
    let child = VARIANT::from(CHILDID_SELF as i32);
    unsafe {
        accessible
            .accLocation(&mut left, &mut top, &mut width, &mut height, &child)
            .ok()?;
    }
    let rect = CaretRect {
        left,
        top,
        right: left + width.max(1),
        bottom: top + height,
    };
    rect.is_usable().then_some(rect)
}
