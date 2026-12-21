use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, CreateFontW, DEFAULT_CHARSET,
    DeleteObject, FW_NORMAL, HBRUSH, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON,
    BS_PUSHBUTTON, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgItem,
    HMENU, IsWindow, PostMessageW, RegisterClassW, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetWindowTextW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::icon::{IconSize, app_icon};

const CLASS_NAME: PCWSTR = w!("TypingSuggestionsSettings");
const CHECKED: usize = 1;
const WIDTH: i32 = 380;
const ROW: i32 = 28;
const MARGIN: i32 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsValues {
    pub enabled: bool,
    pub learn: bool,
    pub base_dictionary: bool,
    pub english: bool,
    pub azerbaijani: bool,
    pub typo_correction: bool,
    pub encrypt_model: bool,
    pub autostart: bool,
    pub check_for_updates: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    Save(SettingsValues),
    EditConfigFile,
}

#[derive(Clone, Copy)]
#[repr(i32)]
enum Control {
    Enabled = 101,
    Learn,
    BaseDictionary,
    English,
    Azerbaijani,
    TypoCorrection,
    EncryptModel,
    Autostart,
    CheckForUpdates,
    Stats,
    EditConfig,
    Save,
    Close,
}

const CHECKBOXES: [(Control, PCWSTR, i32); 9] = [
    (Control::Enabled, w!("Show suggestions"), 0),
    (Control::Learn, w!("Learn from my typing"), 0),
    (Control::BaseDictionary, w!("Built-in dictionaries"), 0),
    (Control::English, w!("English"), 20),
    (Control::Azerbaijani, w!("Azerbaijani"), 20),
    (Control::TypoCorrection, w!("Offer typo corrections"), 0),
    (
        Control::EncryptModel,
        w!("Encrypt learned words (Windows DPAPI)"),
        0,
    ),
    (Control::Autostart, w!("Start with Windows"), 0),
    (
        Control::CheckForUpdates,
        w!("Check GitHub for new versions once a day"),
        0,
    ),
];

thread_local! {
    static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
    static FONT: Cell<Option<HFONT>> = const { Cell::new(None) };
    static NOTIFY: Cell<Option<(HWND, u32)>> = const { Cell::new(None) };
    static PENDING: RefCell<Vec<SettingsAction>> = const { RefCell::new(Vec::new()) };
}

pub fn take_actions() -> Vec<SettingsAction> {
    PENDING.with(|pending| std::mem::take(&mut *pending.borrow_mut()))
}

fn scale(value: i32, dpi: u32) -> i32 {
    value * dpi as i32 / 96
}

pub fn open(
    controller: HWND,
    notify_message: u32,
    values: SettingsValues,
    stats: &str,
) -> anyhow::Result<()> {
    NOTIFY.with(|notify| notify.set(Some((controller, notify_message))));
    if let Some(window) = WINDOW.with(Cell::get)
        && unsafe { IsWindow(Some(window)) }.as_bool()
    {
        apply_values(window, values);
        set_stats(window, stats);
        unsafe {
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
        }
        return Ok(());
    }

    let instance = unsafe { GetModuleHandleW(None)? };
    let class = WNDCLASSW {
        lpfnWndProc: Some(settings_proc),
        hInstance: instance.into(),
        lpszClassName: CLASS_NAME,
        hIcon: app_icon(IconSize::Large),
        hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };

    let dpi = unsafe { GetDpiForSystem() };
    let checkbox_rows = CHECKBOXES.len() as i32;
    let stats_top = MARGIN + checkbox_rows * ROW + 8;
    let stats_height = 4 * 20;
    let buttons_top = stats_top + stats_height + 12;
    let height = buttons_top + 30 + MARGIN;
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    let mut rect = windows::Win32::Foundation::RECT {
        left: 0,
        top: 0,
        right: scale(WIDTH, dpi),
        bottom: scale(height, dpi),
    };
    unsafe { AdjustWindowRectEx(&mut rect, style, false, WINDOW_EX_STYLE::default())? };

    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS_NAME,
            w!("Typing Suggestions settings"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(instance.into()),
            None,
        )?
    };
    WINDOW.with(|cell| cell.set(Some(window)));

    let font = unsafe {
        CreateFontW(
            -scale(12, dpi),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    };
    FONT.with(|cell| cell.set(Some(font)));

    let child = |class: PCWSTR, text: PCWSTR, style: i32, id: Control, x, y, w, h| unsafe {
        let control = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            text,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style as u32),
            scale(x, dpi),
            scale(y, dpi),
            scale(w, dpi),
            scale(h, dpi),
            Some(window),
            Some(HMENU(id as i32 as usize as *mut _)),
            Some(instance.into()),
            None,
        );
        if let Ok(control) = control {
            SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    };

    for (index, (control, label, indent)) in CHECKBOXES.into_iter().enumerate() {
        child(
            w!("BUTTON"),
            label,
            BS_AUTOCHECKBOX | WS_TABSTOP.0 as i32,
            control,
            MARGIN + indent,
            MARGIN + index as i32 * ROW,
            WIDTH - 2 * MARGIN - indent,
            24,
        );
    }
    child(
        w!("STATIC"),
        w!(""),
        0,
        Control::Stats,
        MARGIN,
        stats_top,
        WIDTH - 2 * MARGIN,
        stats_height,
    );
    let button_width = 108;
    let gap = (WIDTH - 2 * MARGIN - 3 * button_width) / 2;
    for (index, (control, label, style)) in [
        (Control::EditConfig, w!("Edit config file"), BS_PUSHBUTTON),
        (Control::Save, w!("Save"), BS_DEFPUSHBUTTON),
        (Control::Close, w!("Close"), BS_PUSHBUTTON),
    ]
    .into_iter()
    .enumerate()
    {
        child(
            w!("BUTTON"),
            label,
            style | WS_TABSTOP.0 as i32,
            control,
            MARGIN + index as i32 * (button_width + gap),
            buttons_top,
            button_width,
            30,
        );
    }

    apply_values(window, values);
    set_stats(window, stats);
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
    }
    Ok(())
}

pub fn update_stats(stats: &str) {
    if let Some(window) = WINDOW.with(Cell::get)
        && unsafe { IsWindow(Some(window)) }.as_bool()
    {
        set_stats(window, stats);
    }
}

fn item(window: HWND, control: Control) -> Option<HWND> {
    unsafe { GetDlgItem(Some(window), control as i32) }.ok()
}

fn set_checked(window: HWND, control: Control, checked: bool) {
    if let Some(item) = item(window, control) {
        unsafe { SendMessageW(item, BM_SETCHECK, Some(WPARAM(usize::from(checked))), None) };
    }
}

fn is_checked(window: HWND, control: Control) -> bool {
    item(window, control).is_some_and(|item| {
        unsafe { SendMessageW(item, BM_GETCHECK, None, None) }.0 as usize == CHECKED
    })
}

fn apply_values(window: HWND, values: SettingsValues) {
    set_checked(window, Control::Enabled, values.enabled);
    set_checked(window, Control::Learn, values.learn);
    set_checked(window, Control::BaseDictionary, values.base_dictionary);
    set_checked(window, Control::English, values.english);
    set_checked(window, Control::Azerbaijani, values.azerbaijani);
    set_checked(window, Control::TypoCorrection, values.typo_correction);
    set_checked(window, Control::EncryptModel, values.encrypt_model);
    set_checked(window, Control::Autostart, values.autostart);
    set_checked(window, Control::CheckForUpdates, values.check_for_updates);
    sync_language_boxes(window);
}

fn sync_language_boxes(window: HWND) {
    let enabled = is_checked(window, Control::BaseDictionary);
    for control in [Control::English, Control::Azerbaijani] {
        if let Some(item) = item(window, control) {
            let _ = unsafe { EnableWindow(item, enabled) };
        }
    }
}

fn read_values(window: HWND) -> SettingsValues {
    SettingsValues {
        enabled: is_checked(window, Control::Enabled),
        learn: is_checked(window, Control::Learn),
        base_dictionary: is_checked(window, Control::BaseDictionary),
        english: is_checked(window, Control::English),
        azerbaijani: is_checked(window, Control::Azerbaijani),
        typo_correction: is_checked(window, Control::TypoCorrection),
        encrypt_model: is_checked(window, Control::EncryptModel),
        autostart: is_checked(window, Control::Autostart),
        check_for_updates: is_checked(window, Control::CheckForUpdates),
    }
}

fn set_stats(window: HWND, stats: &str) {
    if let Some(item) = item(window, Control::Stats) {
        let _ = unsafe { SetWindowTextW(item, &HSTRING::from(stats)) };
    }
}

fn notify(action: SettingsAction) {
    PENDING.with(|pending| pending.borrow_mut().push(action));
    if let Some((controller, message)) = NOTIFY.with(Cell::get) {
        let _ = unsafe { PostMessageW(Some(controller), message, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn settings_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COMMAND if (wparam.0 >> 16) as u32 == BN_CLICKED => {
            let id = (wparam.0 & 0xffff) as i32;
            match id {
                id if id == Control::BaseDictionary as i32 => sync_language_boxes(window),
                id if id == Control::Save as i32 => {
                    notify(SettingsAction::Save(read_values(window)))
                }
                id if id == Control::EditConfig as i32 => notify(SettingsAction::EditConfigFile),
                id if id == Control::Close as i32 => {
                    let _ = unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(window) };
            LRESULT(0)
        }
        WM_DESTROY => {
            WINDOW.with(|cell| cell.set(None));
            if let Some(font) = FONT.with(Cell::take) {
                let _ = unsafe { DeleteObject(HGDIOBJ(font.0)) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
