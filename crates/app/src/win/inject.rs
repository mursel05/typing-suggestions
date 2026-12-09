use std::mem::size_of;

pub const SELF_INJECTED_MARKER: usize = 0x5459_5047;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_BACK,
};

fn key_event(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SELF_INJECTED_MARKER,
            },
        },
    }
}

fn unicode_event(unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | flags,
                time: 0,
                dwExtraInfo: SELF_INJECTED_MARKER,
            },
        },
    }
}

fn send(events: &[INPUT]) -> bool {
    if events.is_empty() {
        return true;
    }
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    sent as usize == events.len()
}

pub fn send_replacement(erase: usize, text: &str) -> bool {
    let backspaces: Vec<INPUT> = (0..erase)
        .flat_map(|_| {
            [
                key_event(VK_BACK, KEYBD_EVENT_FLAGS(0)),
                key_event(VK_BACK, KEYEVENTF_KEYUP),
            ]
        })
        .collect();
    let typed: Vec<INPUT> = text
        .encode_utf16()
        .flat_map(|unit| {
            [
                unicode_event(unit, KEYBD_EVENT_FLAGS(0)),
                unicode_event(unit, KEYEVENTF_KEYUP),
            ]
        })
        .collect();
    send(&backspaces) && send(&typed)
}
