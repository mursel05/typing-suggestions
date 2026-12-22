use std::mem::size_of;

pub const SELF_INJECTED_MARKER: usize = 0x5459_5047;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_BACK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    PostMessageW, WM_CHAR, WM_KEYDOWN, WM_KEYUP,
};

const POSTED_TEXT_CLASSES: &[&str] = &["RichEditD2DPT"];
const BACKSPACE_SCAN: u32 = 0x0E;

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

fn send_input(erase: usize, text: &str) -> bool {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Message {
    id: u32,
    wparam: usize,
    lparam: isize,
}

fn text_messages(erase: usize, text: &str) -> Vec<Message> {
    let key_down = Message {
        id: WM_KEYDOWN,
        wparam: usize::from(VK_BACK.0),
        lparam: (BACKSPACE_SCAN << 16 | 1) as isize,
    };
    let key_up = Message {
        id: WM_KEYUP,
        wparam: usize::from(VK_BACK.0),
        lparam: (0xC000_0000 | BACKSPACE_SCAN << 16 | 1) as isize,
    };
    let backspaces = (0..erase).flat_map(|_| [key_down, key_up]);
    let characters = text.encode_utf16().map(|unit| Message {
        id: WM_CHAR,
        wparam: usize::from(unit),
        lparam: 1,
    });
    backspaces.chain(characters).collect()
}

fn takes_posted_text(class: &str) -> bool {
    POSTED_TEXT_CLASSES.contains(&class)
}

fn focused_text_control() -> Option<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        GetGUIThreadInfo(thread, &mut info).ok()?;
    }
    if info.hwndFocus.is_invalid() {
        return None;
    }
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(info.hwndFocus, &mut class) };
    let class = String::from_utf16_lossy(&class[..usize::try_from(length).ok()?]);
    takes_posted_text(&class).then_some(info.hwndFocus)
}

fn post(window: HWND, messages: &[Message]) -> bool {
    messages.iter().all(|message| unsafe {
        PostMessageW(
            Some(window),
            message.id,
            WPARAM(message.wparam),
            LPARAM(message.lparam),
        )
        .is_ok()
    })
}

pub fn send_replacement(erase: usize, text: &str) -> bool {
    if let Some(window) = focused_text_control() {
        let messages = text_messages(erase, text);
        if post(window, &messages[..1.min(messages.len())]) {
            return post(window, &messages[1..]);
        }
        log::warn!("could not post the suggestion to the focused control, using SendInput");
    }
    send_input(erase, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notepad_text_control_gets_posted_characters() {
        assert!(takes_posted_text("RichEditD2DPT"));
        assert!(!takes_posted_text("Edit"));
        assert!(!takes_posted_text("Chrome_RenderWidgetHostHWND"));
    }

    #[test]
    fn every_character_is_its_own_message_so_none_can_repeat_another() {
        let messages = text_messages(0, "the lazy dog");
        assert_eq!(messages.len(), "the lazy dog".len());
        assert!(
            messages
                .iter()
                .all(|message| message.id == WM_CHAR && message.lparam == 1)
        );
        let typed: Vec<u16> = messages
            .iter()
            .map(|message| message.wparam as u16)
            .collect();
        assert_eq!(String::from_utf16(&typed).unwrap(), "the lazy dog");
    }

    #[test]
    fn azerbaijani_letters_are_posted_as_their_own_utf16_units() {
        let messages = text_messages(0, "Günəşli");
        let typed: Vec<u16> = messages
            .iter()
            .map(|message| message.wparam as u16)
            .collect();
        assert_eq!(String::from_utf16(&typed).unwrap(), "Günəşli");
    }

    #[test]
    fn corrections_erase_with_backspace_key_presses_before_the_text() {
        let messages = text_messages(2, "ok");
        let ids: Vec<u32> = messages.iter().map(|message| message.id).collect();
        assert_eq!(
            ids,
            vec![WM_KEYDOWN, WM_KEYUP, WM_KEYDOWN, WM_KEYUP, WM_CHAR, WM_CHAR]
        );
        assert!(
            messages[..4]
                .iter()
                .all(|message| message.wparam == usize::from(VK_BACK.0))
        );
        assert_eq!(messages[1].lparam as u32 >> 30, 0b11);
        assert_eq!(messages[0].lparam as u32 >> 16 & 0xFF, BACKSPACE_SCAN);
    }
}
