use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use engine::Input;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, ToUnicodeEx, VIRTUAL_KEY, VK_BACK,
    VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LCONTROL,
    VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PACKET, VK_PRIOR, VK_RCONTROL,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
};

use super::diagnostics;
use super::inject::SELF_INJECTED_MARKER;
use super::shared::shared;

const TO_UNICODE_KEEP_KEYBOARD_STATE: u32 = 0x4;

thread_local! {
    static SWALLOW_KEY_UP: Cell<Option<u16>> = const { Cell::new(None) };
    static LAST_CYCLE_SEQ: Cell<u64> = const { Cell::new(0) };
    static PENDING_HIGH_SURROGATE: Cell<Option<u16>> = const { Cell::new(None) };
}

pub struct HookThread {
    thread_id: u32,
    handle: JoinHandle<()>,
}

impl HookThread {
    pub fn spawn() -> anyhow::Result<Self> {
        let (sender, receiver) = std::sync::mpsc::channel();
        let handle = thread::Builder::new()
            .name("input-hooks".into())
            .spawn(move || run(sender))?;
        let thread_id = receiver.recv()??;
        Ok(Self { thread_id, handle })
    }

    pub fn stop(self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        let _ = self.handle.join();
    }
}

fn run(ready: std::sync::mpsc::Sender<anyhow::Result<u32>>) {
    if let Err(error) =
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) }
    {
        log::warn!("could not raise input hook thread priority: {error}");
    }
    let installed = unsafe {
        GetModuleHandleW(None).and_then(|module| {
            let keyboard =
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), Some(module.into()), 0)?;
            let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), Some(module.into()), 0)?;
            Ok((keyboard, mouse))
        })
    };
    let (keyboard, mouse) = match installed {
        Ok(hooks) => hooks,
        Err(error) => {
            let _ = ready.send(Err(error.into()));
            return;
        }
    };
    let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));

    let mut message = MSG::default();
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = UnhookWindowsHookEx(keyboard);
        let _ = UnhookWindowsHookEx(mouse);
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let started = Instant::now();
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let swallow = handle_key(wparam.0 as u32, info);
        let delivery_ms = u64::from(unsafe { GetTickCount() }.wrapping_sub(info.time));
        diagnostics::record_hook(started.elapsed(), delivery_ms);
        if swallow {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = wparam.0 as u32;
        let is_click = matches!(
            message,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        );
        if is_click {
            let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            let state = shared();
            if info.flags & LLMHF_INJECTED == 0 && !state.paused.load(Ordering::Relaxed) {
                state.push(Input::Reset);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn is_down(vk: VIRTUAL_KEY) -> bool {
    let state = unsafe { GetAsyncKeyState(i32::from(vk.0)) };
    state < 0
}

#[derive(Clone, Copy)]
struct Modifiers {
    shift: bool,
    control: bool,
    alt: bool,
    win: bool,
}

impl Modifiers {
    fn read() -> Self {
        Self {
            shift: is_down(VK_SHIFT),
            control: is_down(VK_CONTROL),
            alt: is_down(VK_MENU),
            win: is_down(VK_LWIN) || is_down(VK_RWIN),
        }
    }

    fn alt_gr(self) -> bool {
        self.control && self.alt
    }

    fn any(self) -> bool {
        self.shift || self.control || self.alt || self.win
    }
}

fn handle_key(message: u32, info: &KBDLLHOOKSTRUCT) -> bool {
    if info.flags & LLKHF_INJECTED != Default::default() && info.dwExtraInfo == SELF_INJECTED_MARKER
    {
        return false;
    }
    let state = shared();
    let vk = VIRTUAL_KEY(info.vkCode as u16);

    if matches!(message, WM_KEYUP | WM_SYSKEYUP) {
        return SWALLOW_KEY_UP.with(|swallow| {
            let matches = swallow.get() == Some(vk.0);
            if matches {
                swallow.set(None);
            }
            matches
        });
    }
    if !matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) || state.paused.load(Ordering::Relaxed) {
        return false;
    }
    if state.suspended.load(Ordering::Relaxed) {
        return false;
    }

    let modifiers = Modifiers::read();
    if vk == VK_ESCAPE && is_forget_chord(modifiers) && state.suggestion_is_live() {
        SWALLOW_KEY_UP.with(|swallow| swallow.set(Some(vk.0)));
        state.mark_hidden();
        state.push(Input::Forget);
        return true;
    }
    if vk == VK_SPACE && is_control_chord(modifiers) {
        let cycling = LAST_CYCLE_SEQ.with(Cell::get) == state.current_seq();
        if state.suggestion_is_live() || state.offer_is_live() || cycling {
            SWALLOW_KEY_UP.with(|swallow| swallow.set(Some(vk.0)));
            state.mark_hidden();
            state.push(Input::Cycle);
            LAST_CYCLE_SEQ.with(|last| last.set(state.current_seq()));
            return true;
        }
    }
    if vk == VK_RIGHT && is_control_chord(modifiers) && state.suggestion_is_live() {
        SWALLOW_KEY_UP.with(|swallow| swallow.set(Some(vk.0)));
        state.mark_hidden();
        state.push(Input::AcceptWord);
        return true;
    }
    if vk == VK_TAB {
        if !modifiers.any() && state.suggestion_is_live() {
            SWALLOW_KEY_UP.with(|swallow| swallow.set(Some(vk.0)));
            state.mark_hidden();
            state.push(Input::Accept);
            return true;
        }
        state.push(Input::Reset);
        return false;
    }

    if vk == VK_PACKET {
        if let Some(c) = unicode_packet(info.scanCode as u16) {
            state.push(Input::Char(c));
        }
        return false;
    }

    if let Some(input) = classify(vk, info.scanCode, modifiers) {
        for event in input {
            state.push(event);
        }
    }
    false
}

fn is_forget_chord(modifiers: Modifiers) -> bool {
    modifiers.shift && !modifiers.control && !modifiers.alt && !modifiers.win
}

fn is_control_chord(modifiers: Modifiers) -> bool {
    modifiers.control && !modifiers.alt && !modifiers.shift && !modifiers.win
}

fn unicode_packet(unit: u16) -> Option<char> {
    if (0xD800..0xDC00).contains(&unit) {
        PENDING_HIGH_SURROGATE.with(|pending| pending.set(Some(unit)));
        return None;
    }
    let high = PENDING_HIGH_SURROGATE.with(Cell::take);
    let units: Vec<u16> = high.into_iter().chain(Some(unit)).collect();
    char::decode_utf16(units)
        .filter_map(Result::ok)
        .last()
        .filter(|c| !c.is_control())
}

fn is_modifier(vk: VIRTUAL_KEY) -> bool {
    matches!(
        vk,
        VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
            | VK_CAPITAL
    )
}

fn classify(vk: VIRTUAL_KEY, scan_code: u32, modifiers: Modifiers) -> Option<Vec<Input>> {
    if is_modifier(vk) {
        return None;
    }
    match vk {
        VK_ESCAPE => return Some(vec![Input::Dismiss]),
        VK_BACK if modifiers.control && !modifiers.alt => return Some(vec![Input::DeleteWord]),
        VK_BACK => return Some(vec![Input::Backspace]),
        VK_RETURN => return Some(vec![Input::Enter]),
        VK_DELETE => return Some(vec![Input::Dismiss]),
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
        | VK_INSERT => return Some(vec![Input::Reset]),
        _ => {}
    }
    let shortcut = modifiers.win || (modifiers.control != modifiers.alt);
    if shortcut {
        return Some(vec![Input::Reset]);
    }
    let text = translate(vk, scan_code, modifiers);
    if text.is_empty() {
        return None;
    }
    Some(text.into_iter().map(Input::Char).collect())
}

fn translate(vk: VIRTUAL_KEY, scan_code: u32, modifiers: Modifiers) -> Vec<char> {
    let mut keys = [0u8; 256];
    let pressed = 0x80;
    if modifiers.shift {
        keys[usize::from(VK_SHIFT.0)] = pressed;
    }
    if modifiers.alt_gr() {
        keys[usize::from(VK_CONTROL.0)] = pressed;
        keys[usize::from(VK_MENU.0)] = pressed;
        keys[usize::from(VK_LCONTROL.0)] = pressed;
        keys[usize::from(VK_RMENU.0)] = pressed;
    }
    if unsafe { GetKeyState(i32::from(VK_CAPITAL.0)) } & 1 != 0 {
        keys[usize::from(VK_CAPITAL.0)] = 0x01;
    }

    let layout = unsafe {
        let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        GetKeyboardLayout(foreground_thread)
    };
    let mut buffer = [0u16; 8];
    let written = unsafe {
        ToUnicodeEx(
            u32::from(vk.0),
            scan_code,
            &keys,
            &mut buffer,
            TO_UNICODE_KEEP_KEYBOARD_STATE,
            Some(layout),
        )
    };
    if written <= 0 {
        return Vec::new();
    }
    char::decode_utf16(buffer[..written as usize].iter().copied())
        .filter_map(Result::ok)
        .filter(|c| !c.is_control())
        .collect()
}
