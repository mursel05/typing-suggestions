use std::mem::size_of;
use std::thread;
use std::time::Duration;

pub const SELF_INJECTED_MARKER: usize = 0x5459_5047;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, HKL, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MapVirtualKeyExW, SendInput, ToUnicodeEx, VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

const UNICODE_PACING: Duration = Duration::from_millis(8);
const TO_UNICODE_KEEP_KEYBOARD_STATE: u32 = 0x4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    vk: u16,
    scan: u16,
    shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stroke {
    Key(Key),
    Unicode(u16),
}

fn plan(text: &str, lookup: impl Fn(u16) -> Option<Key>) -> Vec<Stroke> {
    text.encode_utf16()
        .map(|unit| lookup(unit).map_or(Stroke::Unicode(unit), Stroke::Key))
        .collect()
}

fn keyboard_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: SELF_INJECTED_MARKER,
            },
        },
    }
}

fn press(key: Key) -> [INPUT; 2] {
    [
        keyboard_input(key.vk, key.scan, KEYBD_EVENT_FLAGS(0)),
        keyboard_input(key.vk, key.scan, KEYEVENTF_KEYUP),
    ]
}

const SHIFT: Key = Key {
    vk: VK_LSHIFT.0,
    scan: 0x2A,
    shift: false,
};

fn batches(strokes: &[Stroke]) -> Vec<Vec<INPUT>> {
    let mut batches = Vec::new();
    let mut current = Vec::new();
    for stroke in strokes {
        match *stroke {
            Stroke::Key(key) if key.shift => {
                current.push(keyboard_input(SHIFT.vk, SHIFT.scan, KEYBD_EVENT_FLAGS(0)));
                current.extend(press(key));
                current.push(keyboard_input(SHIFT.vk, SHIFT.scan, KEYEVENTF_KEYUP));
            }
            Stroke::Key(key) => current.extend(press(key)),
            Stroke::Unicode(unit) => {
                current.push(keyboard_input(0, unit, KEYEVENTF_UNICODE));
                current.push(keyboard_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                batches.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

fn send(events: &[INPUT]) -> bool {
    if events.is_empty() {
        return true;
    }
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    sent as usize == events.len()
}

fn foreground_layout() -> HKL {
    unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        GetKeyboardLayout(thread)
    }
}

fn modifiers_held() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(|vk| unsafe { GetAsyncKeyState(i32::from(vk.0)) } < 0)
}

fn layout_key(unit: u16, layout: HKL, caps_lock: bool) -> Option<Key> {
    if char::from_u32(u32::from(unit)).is_none_or(char::is_control) {
        return None;
    }
    let scanned = unsafe { VkKeyScanExW(unit, layout) };
    if scanned == -1 {
        return None;
    }
    let [vk, modifiers] = (scanned as u16).to_le_bytes();
    if modifiers & !1 != 0 {
        return None;
    }
    let vk = u16::from(vk);
    let scan = unsafe { MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_VSC, Some(layout)) } as u16;
    if scan == 0 {
        return None;
    }
    [modifiers & 1 != 0, modifiers & 1 == 0]
        .into_iter()
        .find(|&shift| typed_unit(vk, scan, shift, caps_lock, layout) == Some(unit))
        .map(|shift| Key { vk, scan, shift })
}

fn typed_unit(vk: u16, scan: u16, shift: bool, caps_lock: bool, layout: HKL) -> Option<u16> {
    let mut keys = [0u8; 256];
    if shift {
        keys[usize::from(VK_SHIFT.0)] = 0x80;
        keys[usize::from(VK_LSHIFT.0)] = 0x80;
    }
    if caps_lock {
        keys[usize::from(VK_CAPITAL.0)] = 0x01;
    }
    let mut buffer = [0u16; 4];
    let written = unsafe {
        ToUnicodeEx(
            u32::from(vk),
            u32::from(scan),
            &keys,
            &mut buffer,
            TO_UNICODE_KEEP_KEYBOARD_STATE,
            Some(layout),
        )
    };
    (written == 1).then_some(buffer[0])
}

pub fn send_replacement(erase: usize, text: &str) -> bool {
    let backspace = Key {
        vk: VK_BACK.0,
        scan: 0x0E,
        shift: false,
    };
    let backspaces: Vec<INPUT> = (0..erase).flat_map(|_| press(backspace)).collect();
    let strokes = if modifiers_held() {
        plan(text, |_| None)
    } else {
        let layout = foreground_layout();
        let caps_lock = unsafe { GetKeyState(i32::from(VK_CAPITAL.0)) } & 1 != 0;
        plan(text, |unit| layout_key(unit, layout, caps_lock))
    };
    if !send(&backspaces) {
        return false;
    }
    let batches = batches(&strokes);
    for (index, batch) in batches.iter().enumerate() {
        if index > 0 {
            thread::sleep(UNICODE_PACING);
        }
        if !send(batch) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ascii_layout(unit: u16) -> Option<Key> {
        let c = char::from_u32(u32::from(unit))?;
        if !c.is_ascii_alphanumeric() && c != ' ' {
            return None;
        }
        let upper = c.to_ascii_uppercase() as u16;
        Some(Key {
            vk: upper,
            scan: upper & 0xFF,
            shift: c.is_ascii_uppercase(),
        })
    }

    fn info(input: &INPUT) -> (u16, u16, KEYBD_EVENT_FLAGS, usize) {
        let ki = unsafe { input.Anonymous.ki };
        (ki.wVk.0, ki.wScan, ki.dwFlags, ki.dwExtraInfo)
    }

    fn unicode_units(batch: &[INPUT]) -> Vec<u16> {
        batch
            .iter()
            .map(info)
            .filter(|(_, _, flags, _)| *flags == KEYEVENTF_UNICODE)
            .map(|(_, scan, _, _)| scan)
            .collect()
    }

    #[test]
    fn characters_on_the_layout_are_typed_as_real_keys_not_unicode_packets() {
        let strokes = plan("today", ascii_layout);
        assert!(
            strokes
                .iter()
                .all(|stroke| matches!(stroke, Stroke::Key(_)))
        );
        let batches = batches(&strokes);
        assert_eq!(batches.len(), 1);
        assert!(unicode_units(&batches[0]).is_empty());
        let downs: Vec<u16> = batches[0]
            .iter()
            .map(info)
            .filter(|(_, _, flags, _)| flags.0 == 0)
            .map(|(vk, _, _, _)| vk)
            .collect();
        assert_eq!(downs, "TODAY".encode_utf16().collect::<Vec<_>>());
    }

    #[test]
    fn no_two_unicode_packets_share_one_send() {
        let strokes = plan("ğəşy", |_| None);
        let batches = batches(&strokes);
        assert_eq!(batches.len(), 4);
        for (batch, unit) in batches.iter().zip("ğəşy".encode_utf16()) {
            assert_eq!(unicode_units(batch), vec![unit]);
        }
    }

    #[test]
    fn characters_missing_from_the_layout_fall_back_to_unicode() {
        let strokes = plan("Gəl", ascii_layout);
        assert_eq!(
            strokes,
            vec![
                Stroke::Key(Key {
                    vk: u16::from(b'G'),
                    scan: u16::from(b'G'),
                    shift: true
                }),
                Stroke::Unicode('ə' as u16),
                Stroke::Key(Key {
                    vk: u16::from(b'L'),
                    scan: u16::from(b'L'),
                    shift: false
                }),
            ]
        );
        let batches = batches(&strokes);
        assert_eq!(batches.len(), 2);
        assert_eq!(unicode_units(&batches[0]), vec!['ə' as u16]);
        assert!(unicode_units(&batches[1]).is_empty());
    }

    #[test]
    fn shifted_keys_are_wrapped_in_a_shift_press_and_every_key_is_released() {
        let batches = batches(&plan("Hi", ascii_layout));
        let events: Vec<_> = batches.concat().iter().map(info).collect();
        assert_eq!(
            events
                .iter()
                .map(|(vk, _, flags, _)| (*vk, flags.0 & KEYEVENTF_KEYUP.0 != 0))
                .collect::<Vec<_>>(),
            vec![
                (VK_LSHIFT.0, false),
                (u16::from(b'H'), false),
                (u16::from(b'H'), true),
                (VK_LSHIFT.0, true),
                (u16::from(b'I'), false),
                (u16::from(b'I'), true),
            ]
        );
        assert!(
            events
                .iter()
                .all(|(_, _, _, extra)| *extra == SELF_INJECTED_MARKER)
        );
    }
}
