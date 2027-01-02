use std::cell::RefCell;
use std::ffi::c_void;

use engine::CaretRect;
use engine::predictor::has_text_ahead_on_line;
use windows::Win32::Foundation::{CloseHandle, E_FAIL, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextPattern2, IUIAutomationTextRange, IUIAutomationValuePattern,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TextUnit_Character,
    TreeScope_Descendants, UIA_E_TIMEOUT, UIA_HasKeyboardFocusPropertyId, UIA_TextPattern2Id,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ES_PASSWORD, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId,
};
use windows::core::{BOOL, Interface, PWSTR};

use super::caret;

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

const SHELL_SURFACE_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Windows.UI.Core.CoreWindow",
    "Progman",
    "WorkerW",
];

fn class_name(window: HWND) -> Option<String> {
    let mut class = [0u16; 128];
    let length = unsafe { GetClassNameW(window, &mut class) };
    (length > 0).then(|| String::from_utf16_lossy(&class[..length as usize]))
}

pub fn is_shell_surface(window: HWND) -> bool {
    let Some(name) = class_name(window) else {
        return true;
    };
    SHELL_SURFACE_CLASSES
        .iter()
        .any(|shell| shell.eq_ignore_ascii_case(&name))
}

pub fn is_win32_password_edit(window: HWND) -> bool {
    let Some(name) = class_name(window) else {
        return false;
    };
    if !name.eq_ignore_ascii_case("Edit") && !name.to_ascii_lowercase().contains("edit") {
        return false;
    }
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) };
    style & ES_PASSWORD as isize != 0
}

const ANSWER_TIMEOUT_MS: u32 = 500;
const CHARS_CHECKED_AHEAD_OF_CARET: i32 = 64;

const WEB_VIEW_HOST_CLASS: &str = "Chrome_WidgetWin_0";

fn hosts_web_view(class: &str) -> bool {
    class == WEB_VIEW_HOST_CLASS
}

fn focused_web_view() -> Option<HWND> {
    let focus = caret::focus_info(unsafe { GetForegroundWindow() })?.focus;
    class_name(focus)
        .is_some_and(|class| hosts_web_view(&class))
        .then_some(focus)
}

struct WebViewField {
    web_view: HWND,
    element: IUIAutomationElement,
}

pub struct Automation {
    client: IUIAutomation,
    web_view_field: RefCell<Option<WebViewField>>,
}

impl Automation {
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let client: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let timeouts: IUIAutomation2 = client.cast()?;
            timeouts.SetConnectionTimeout(ANSWER_TIMEOUT_MS)?;
            timeouts.SetTransactionTimeout(ANSWER_TIMEOUT_MS)?;
            Ok(Self {
                client,
                web_view_field: RefCell::new(None),
            })
        }
    }

    fn focused_element(&self) -> windows::core::Result<IUIAutomationElement> {
        match focused_web_view() {
            Some(web_view) => self.focused_in_web_view(web_view),
            None => unsafe { self.client.GetFocusedElement() },
        }
    }

    fn focused_in_web_view(&self, web_view: HWND) -> windows::core::Result<IUIAutomationElement> {
        let known = self
            .web_view_field
            .take()
            .filter(|field| field.web_view == web_view)
            .map(|field| field.element)
            .filter(|element| {
                unsafe { element.CurrentHasKeyboardFocus() }.is_ok_and(|focused| focused.as_bool())
            });
        let element = match known {
            Some(element) => element,
            None => unsafe {
                let has_focus = self.client.CreatePropertyCondition(
                    UIA_HasKeyboardFocusPropertyId,
                    &VARIANT::from(true),
                )?;
                self.client
                    .ElementFromHandle(web_view)?
                    .FindFirst(TreeScope_Descendants, &has_focus)
                    .map_err(|error| {
                        if error.code().is_ok() {
                            windows::core::Error::new(E_FAIL, "nothing in the web view has focus")
                        } else {
                            error
                        }
                    })?
            },
        };
        self.web_view_field.replace(Some(WebViewField {
            web_view,
            element: element.clone(),
        }));
        Ok(element)
    }

    pub fn focused_is_off_limits(&self) -> windows::core::Result<bool> {
        unsafe {
            let element = self.focused_element()?;
            is_off_limits(&element)
        }
    }
}

pub fn timed_out(error: &windows::core::Error) -> bool {
    error.code().0 as u32 == UIA_E_TIMEOUT
}

unsafe fn is_off_limits(element: &IUIAutomationElement) -> windows::core::Result<bool> {
    unsafe { Ok(element.CurrentIsPassword()?.as_bool() || is_read_only(element)?) }
}

pub struct TextContext {
    pub before_caret: String,
    pub caret: Option<CaretRect>,
    pub text_ahead: bool,
}

impl Automation {
    pub fn text_context(&self, max_chars: i32) -> windows::core::Result<Option<TextContext>> {
        unsafe {
            let element = self.focused_element()?;
            if is_off_limits(&element)? {
                return Ok(None);
            }
            let Some(caret) = caret_range(&element) else {
                return Ok(None);
            };
            let before = caret.Clone()?;
            before.MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &caret,
                TextPatternRangeEndpoint_Start,
            )?;
            before.MoveEndpointByUnit(
                TextPatternRangeEndpoint_Start,
                TextUnit_Character,
                -max_chars,
            )?;
            let before_caret =
                String::from_utf16_lossy(&before.GetText(max_chars.saturating_mul(2))?);
            let caret_rect = range_caret_rect(&caret, &before_caret);
            Ok(Some(TextContext {
                before_caret,
                caret: caret_rect,
                text_ahead: range_has_text_ahead(&caret),
            }))
        }
    }

    pub fn caret_has_text_ahead(&self) -> bool {
        unsafe {
            self.focused_element()
                .and_then(|element| element_has_text_ahead(&element))
                .unwrap_or(false)
        }
    }

    pub fn shows_caret(&self, caret: CaretRect) -> bool {
        unsafe {
            self.focused_element()
                .and_then(|element| element_shows_caret(&element, caret))
                .unwrap_or(true)
        }
    }

    pub fn caret(&self) -> Option<CaretRect> {
        unsafe {
            let element = self.focused_element().ok()?;
            if is_read_only(&element).ok()? {
                return None;
            }
            let caret = caret_range(&element)?;
            let before = caret.Clone().ok()?;
            before
                .MoveEndpointByRange(
                    TextPatternRangeEndpoint_End,
                    &caret,
                    TextPatternRangeEndpoint_Start,
                )
                .ok()?;
            before
                .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1)
                .ok()?;
            let previous = before
                .GetText(4)
                .map(|text| String::from_utf16_lossy(&text))
                .unwrap_or_default();
            range_caret_rect(&caret, &previous)
        }
    }
}

unsafe fn element_shows_caret(
    element: &IUIAutomationElement,
    caret: CaretRect,
) -> windows::core::Result<bool> {
    unsafe {
        if element.CurrentIsOffscreen()?.as_bool() {
            return Ok(false);
        }
        let field = element.CurrentBoundingRectangle()?;
        let has_area = field.right > field.left && field.bottom > field.top;
        Ok(!has_area || caret.is_inside(field.left, field.top, field.right, field.bottom))
    }
}

unsafe fn is_read_only(element: &IUIAutomationElement) -> windows::core::Result<bool> {
    let read_only = unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|pattern| pattern.CurrentIsReadOnly())
    };
    match read_only {
        Ok(read_only) => Ok(read_only.as_bool()),
        Err(error) if timed_out(&error) => Err(error),
        Err(_) => Ok(false),
    }
}

unsafe fn caret_range(element: &IUIAutomationElement) -> Option<IUIAutomationTextRange> {
    unsafe {
        if let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
        {
            let mut active = BOOL(0);
            if let Ok(range) = pattern.GetCaretRange(&mut active) {
                return Some(range);
            }
        }
        let pattern = element
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        let selection = pattern.GetSelection().ok()?;
        if selection.Length().ok()? < 1 {
            return None;
        }
        selection.GetElement(0).ok()
    }
}

unsafe fn element_has_text_ahead(element: &IUIAutomationElement) -> windows::core::Result<bool> {
    unsafe {
        if is_off_limits(element)? {
            return Ok(false);
        }
        match caret_range(element) {
            Some(caret) => Ok(has_text_ahead_on_line(&text_after(
                &caret,
                CHARS_CHECKED_AHEAD_OF_CARET,
            )?)),
            None => Ok(false),
        }
    }
}

unsafe fn range_has_text_ahead(caret: &IUIAutomationTextRange) -> bool {
    unsafe {
        text_after(caret, CHARS_CHECKED_AHEAD_OF_CARET)
            .is_ok_and(|after| has_text_ahead_on_line(&after))
    }
}

unsafe fn text_after(caret: &IUIAutomationTextRange, chars: i32) -> windows::core::Result<String> {
    unsafe {
        let after = caret.Clone()?;
        after.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            caret,
            TextPatternRangeEndpoint_Start,
        )?;
        after.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, chars)?;
        Ok(String::from_utf16_lossy(
            &after.GetText(chars.saturating_mul(2))?,
        ))
    }
}

unsafe fn range_caret_rect(
    caret: &IUIAutomationTextRange,
    before_caret: &str,
) -> Option<CaretRect> {
    unsafe {
        let collapsed = caret.Clone().ok()?;
        collapsed
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                caret,
                TextPatternRangeEndpoint_Start,
            )
            .ok()?;
        if let Some(&[x, y, _, height]) = bounding_rects(&collapsed).first() {
            return rect_at(x, y, height);
        }
        let starts_line = before_caret.is_empty() || before_caret.ends_with(['\n', '\r']);
        if !starts_line {
            let previous = collapsed.Clone().ok()?;
            previous
                .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1)
                .ok()?;
            if let Some(&[x, y, width, height]) = bounding_rects(&previous).last() {
                return rect_at(x + width, y, height);
            }
        }
        let next = collapsed.Clone().ok()?;
        next.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 1)
            .ok()?;
        let &[x, y, _, height] = bounding_rects(&next).first()?;
        rect_at(x, y, height)
    }
}

fn rect_at(x: f64, y: f64, height: f64) -> Option<CaretRect> {
    if height <= 0.0 {
        return None;
    }
    let left = x.round() as i32;
    let top = y.round() as i32;
    Some(CaretRect {
        left,
        top,
        right: left + 1,
        bottom: top + height.round() as i32,
    })
}

unsafe fn bounding_rects(range: &IUIAutomationTextRange) -> Vec<[f64; 4]> {
    unsafe {
        let Ok(array) = range.GetBoundingRectangles() else {
            return Vec::new();
        };
        if array.is_null() {
            return Vec::new();
        }
        let mut rects = Vec::new();
        if let (Ok(lower), Ok(upper)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1))
        {
            let count = usize::try_from(upper - lower + 1).unwrap_or(0);
            let mut data: *mut c_void = std::ptr::null_mut();
            if count >= 4 && SafeArrayAccessData(array, &mut data).is_ok() {
                let values = std::slice::from_raw_parts(data.cast::<f64>(), count);
                let (chunks, _) = values.as_chunks::<4>();
                rects.extend(chunks.iter().copied().filter(|rect| rect[3] > 0.0));
                let _ = SafeArrayUnaccessData(array);
            }
        }
        let _ = SafeArrayDestroy(array);
        rects
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::Win32::UI::Controls::EM_SETSEL;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        SendMessageW, WINDOW_EX_STYLE, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::w;

    use super::*;

    #[test]
    fn only_the_window_an_app_embeds_a_web_view_in_is_searched() {
        assert!(hosts_web_view("Chrome_WidgetWin_0"));
        assert!(!hosts_web_view("Chrome_WidgetWin_1"));
        assert!(!hosts_web_view("Chrome_RenderWidgetHostHWND"));
        assert!(!hosts_web_view("Edit"));
    }

    #[test]
    fn a_frozen_app_is_given_up_on_quickly_and_counts_as_timed_out() {
        let (window_sender, window_receiver) = mpsc::channel();
        let (freeze_sender, freeze_receiver) = mpsc::channel::<()>();
        let (frozen_sender, frozen_receiver) = mpsc::channel();
        let (finish_sender, finish_receiver) = mpsc::channel::<()>();
        let app = thread::spawn(move || unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("Static"),
                w!("frozen"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            window_sender.send(window.0 as isize).unwrap();
            while freeze_receiver.try_recv().is_err() {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(1));
            }
            frozen_sender.send(()).unwrap();
            let _ = finish_receiver.recv();
            let _ = DestroyWindow(window);
        });

        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let automation = Automation::new().unwrap();
        let window = HWND(window_receiver.recv().unwrap() as *mut _);
        let element = element_from_handle(&automation, window);
        freeze_sender.send(()).unwrap();
        frozen_receiver.recv().unwrap();

        let started = Instant::now();
        let result = unsafe { is_off_limits(&element) };
        let elapsed = started.elapsed();
        finish_sender.send(()).unwrap();
        app.join().unwrap();

        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
        assert!(result.is_err_and(|error| timed_out(&error)));
    }

    #[test]
    fn a_caret_in_an_edit_control_sees_the_text_left_on_its_line() {
        let (window_sender, window_receiver) = mpsc::channel();
        let (finish_sender, finish_receiver) = mpsc::channel::<()>();
        let app = thread::spawn(move || unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("Edit"),
                w!("sometimes ok   "),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                200,
                20,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            window_sender.send(window.0 as isize).unwrap();
            while finish_receiver.try_recv().is_err() {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(1));
            }
            let _ = DestroyWindow(window);
        });

        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let automation = Automation::new().unwrap();
        let window = HWND(window_receiver.recv().unwrap() as *mut _);
        let element = element_from_handle(&automation, window);
        let text_ahead_at = |position: usize| unsafe {
            SendMessageW(
                window,
                EM_SETSEL,
                Some(WPARAM(position)),
                Some(LPARAM(position as isize)),
            );
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match element_has_text_ahead(&element) {
                    Err(error) if timed_out(&error) && Instant::now() < deadline => {}
                    answer => break answer,
                }
            }
        };
        let answers = [4, 9, 12].map(text_ahead_at);
        finish_sender.send(()).unwrap();
        app.join().unwrap();

        assert!(
            matches!(answers, [Ok(true), Ok(true), Ok(false)]),
            "{answers:?}"
        );
    }

    #[test]
    fn experiment_busy_window_thread() {
        let (window_sender, window_receiver) = mpsc::channel();
        let (finish_sender, finish_receiver) = mpsc::channel::<()>();
        let app = thread::spawn(move || unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("Static"),
                w!("busy"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            window_sender.send(window.0 as isize).unwrap();
            thread::sleep(Duration::from_millis(1500));
            while finish_receiver.try_recv().is_err() {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                thread::sleep(Duration::from_millis(1));
            }
            let _ = DestroyWindow(window);
        });

        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        let automation = Automation::new().unwrap();
        let window = HWND(window_receiver.recv().unwrap() as *mut _);
        let started = Instant::now();
        let first = unsafe { automation.client.ElementFromHandle(window) };
        let first = first
            .map(|_| "an element".to_owned())
            .unwrap_or_else(|error| format!("{:#010x} {}", error.code().0, error.message()));
        println!(
            "EXPERIMENT first lookup after {:?}: {first}",
            started.elapsed()
        );
        let element = element_from_handle(&automation, window);
        let name = unsafe { element.CurrentName() }
            .map(|name| String::from_utf16_lossy(&name))
            .unwrap_or_default();
        println!(
            "EXPERIMENT retried lookup after {:?}: window '{name}'",
            started.elapsed()
        );
        finish_sender.send(()).unwrap();
        app.join().unwrap();
    }

    fn element_from_handle(automation: &Automation, window: HWND) -> IUIAutomationElement {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match unsafe { automation.client.ElementFromHandle(window) } {
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                element => break element.unwrap(),
            }
        }
    }
}
