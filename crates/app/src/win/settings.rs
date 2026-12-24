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
    HMENU, IDOK, IDYES, IsWindow, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MB_YESNO,
    MessageBoxW, PostMessageW, RegisterClassW, SW_SHOW, SendMessageW, SetForegroundWindow,
    SetWindowTextW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_SETFONT, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

use engine::Language;

use super::icon::{IconSize, app_icon};

const CLASS_NAME: PCWSTR = w!("TypingSuggestionsSettings");
const CHECKED: usize = 1;
const WIDTH: i32 = 380;
const ROW: i32 = 28;
const MARGIN: i32 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsValues {
    pub enabled: bool,
    pub learn: bool,
    pub base_dictionary: bool,
    pub languages: Vec<Language>,
    pub typo_correction: bool,
    pub encrypt_model: bool,
    pub autostart: bool,
    pub check_for_updates: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsAction {
    Save(SettingsValues),
    CheckForUpdates,
    ExportWords(HWND),
    ResetModel,
    ReloadConfig,
    EditConfigFile,
}

#[derive(Clone, Copy)]
#[repr(i32)]
enum Control {
    Enabled = 101,
    Learn,
    BaseDictionary,
    TypoCorrection,
    EncryptModel,
    Autostart,
    CheckForUpdates,
    Stats,
    EditConfig,
    ReloadConfig,
    CheckNow,
    ExportWords,
    ResetModel,
    Save,
    Close,
    FirstLanguage = 200,
}

const LANGUAGE_INDENT: i32 = 20;
const BUTTON_HEIGHT: i32 = 30;
const BUTTON_GAP: i32 = 8;
const BUTTON_WIDTH: i32 = (WIDTH - 2 * MARGIN - BUTTON_GAP) / 2;
const TOOL_ROWS: i32 = 3;

const OPTIONS_BEFORE_LANGUAGES: [(Control, PCWSTR); 3] = [
    (Control::Enabled, w!("Show suggestions")),
    (Control::Learn, w!("Learn from my typing")),
    (Control::BaseDictionary, w!("Built-in dictionaries")),
];

const OPTIONS_AFTER_LANGUAGES: [(Control, PCWSTR); 4] = [
    (Control::TypoCorrection, w!("Offer typo corrections")),
    (
        Control::EncryptModel,
        w!("Encrypt learned words (Windows DPAPI)"),
    ),
    (Control::Autostart, w!("Start with Windows")),
    (Control::CheckForUpdates, w!("Automatic updates")),
];

fn language_control(index: usize) -> i32 {
    Control::FirstLanguage as i32 + index as i32
}

fn language_label(language: Language) -> String {
    if language.pack().is_some() {
        language.name().to_owned()
    } else {
        format!("{} (downloads when you save)", language.name())
    }
}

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
        apply_values(window, &values);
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
    let checkbox_rows = (OPTIONS_BEFORE_LANGUAGES.len()
        + Language::all().count()
        + OPTIONS_AFTER_LANGUAGES.len()) as i32;
    let stats_top = MARGIN + checkbox_rows * ROW + 8;
    let stats_height = 4 * 20;
    let buttons_top = stats_top + stats_height + 12;
    let save_top = buttons_top + TOOL_ROWS * (BUTTON_HEIGHT + BUTTON_GAP) + 8;
    let height = save_top + BUTTON_HEIGHT + MARGIN;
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

    let child = |class: PCWSTR, text: PCWSTR, style: i32, id: i32, x, y, w, h| unsafe {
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
            Some(HMENU(id as usize as *mut _)),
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

    let languages: Vec<(i32, HSTRING)> = Language::all()
        .enumerate()
        .map(|(index, language)| {
            (
                language_control(index),
                HSTRING::from(language_label(language)),
            )
        })
        .collect();
    let option = |(control, label): (Control, PCWSTR)| (control as i32, label, 0);
    let rows = OPTIONS_BEFORE_LANGUAGES
        .into_iter()
        .map(option)
        .chain(
            languages
                .iter()
                .map(|(id, label)| (*id, PCWSTR(label.as_ptr()), LANGUAGE_INDENT)),
        )
        .chain(OPTIONS_AFTER_LANGUAGES.into_iter().map(option));
    for (index, (id, label, indent)) in rows.enumerate() {
        child(
            w!("BUTTON"),
            label,
            BS_AUTOCHECKBOX | WS_TABSTOP.0 as i32,
            id,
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
        Control::Stats as i32,
        MARGIN,
        stats_top,
        WIDTH - 2 * MARGIN,
        stats_height,
    );
    let left = MARGIN;
    let right = MARGIN + BUTTON_WIDTH + BUTTON_GAP;
    let tool_row = |row: i32| buttons_top + row * (BUTTON_HEIGHT + BUTTON_GAP);
    let buttons = [
        (
            Control::CheckNow,
            w!("Check for updates now"),
            BS_PUSHBUTTON,
            left,
            tool_row(0),
        ),
        (
            Control::ReloadConfig,
            w!("Reload settings"),
            BS_PUSHBUTTON,
            right,
            tool_row(0),
        ),
        (
            Control::ExportWords,
            w!("Export learned words..."),
            BS_PUSHBUTTON,
            left,
            tool_row(1),
        ),
        (
            Control::ResetModel,
            w!("Reset learned words..."),
            BS_PUSHBUTTON,
            right,
            tool_row(1),
        ),
        (
            Control::EditConfig,
            w!("Edit config file"),
            BS_PUSHBUTTON,
            left,
            tool_row(2),
        ),
        (Control::Save, w!("Save"), BS_DEFPUSHBUTTON, left, save_top),
        (Control::Close, w!("Close"), BS_PUSHBUTTON, right, save_top),
    ];
    for (control, label, style, x, y) in buttons {
        child(
            w!("BUTTON"),
            label,
            style | WS_TABSTOP.0 as i32,
            control as i32,
            x,
            y,
            BUTTON_WIDTH,
            BUTTON_HEIGHT,
        );
    }

    apply_values(window, &values);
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

pub fn update_language_labels() {
    if let Some(window) = WINDOW.with(Cell::get)
        && unsafe { IsWindow(Some(window)) }.as_bool()
    {
        for (index, language) in Language::all().enumerate() {
            set_text(window, language_control(index), &language_label(language));
        }
    }
}

fn item(window: HWND, control: i32) -> Option<HWND> {
    unsafe { GetDlgItem(Some(window), control) }.ok()
}

fn set_text(window: HWND, control: i32, text: &str) {
    if let Some(item) = item(window, control) {
        let _ = unsafe { SetWindowTextW(item, &HSTRING::from(text)) };
    }
}

fn set_checked(window: HWND, control: i32, checked: bool) {
    if let Some(item) = item(window, control) {
        unsafe { SendMessageW(item, BM_SETCHECK, Some(WPARAM(usize::from(checked))), None) };
    }
}

fn is_checked(window: HWND, control: i32) -> bool {
    item(window, control).is_some_and(|item| {
        unsafe { SendMessageW(item, BM_GETCHECK, None, None) }.0 as usize == CHECKED
    })
}

fn apply_values(window: HWND, values: &SettingsValues) {
    let options = [
        (Control::Enabled, values.enabled),
        (Control::Learn, values.learn),
        (Control::BaseDictionary, values.base_dictionary),
        (Control::TypoCorrection, values.typo_correction),
        (Control::EncryptModel, values.encrypt_model),
        (Control::Autostart, values.autostart),
        (Control::CheckForUpdates, values.check_for_updates),
    ];
    for (control, checked) in options {
        set_checked(window, control as i32, checked);
    }
    for (index, language) in Language::all().enumerate() {
        let control = language_control(index);
        set_checked(window, control, values.languages.contains(&language));
        set_text(window, control, &language_label(language));
    }
    sync_language_boxes(window);
}

fn sync_language_boxes(window: HWND) {
    let enabled = is_checked(window, Control::BaseDictionary as i32);
    for index in 0..Language::all().count() {
        if let Some(item) = item(window, language_control(index)) {
            let _ = unsafe { EnableWindow(item, enabled) };
        }
    }
}

fn read_values(window: HWND) -> SettingsValues {
    let checked = |control: Control| is_checked(window, control as i32);
    SettingsValues {
        enabled: checked(Control::Enabled),
        learn: checked(Control::Learn),
        base_dictionary: checked(Control::BaseDictionary),
        languages: Language::all()
            .enumerate()
            .filter(|&(index, _)| is_checked(window, language_control(index)))
            .map(|(_, language)| language)
            .collect(),
        typo_correction: checked(Control::TypoCorrection),
        encrypt_model: checked(Control::EncryptModel),
        autostart: checked(Control::Autostart),
        check_for_updates: checked(Control::CheckForUpdates),
    }
}

fn set_stats(window: HWND, stats: &str) {
    set_text(window, Control::Stats as i32, stats);
}

fn confirm_reset(window: HWND) -> bool {
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            w!(
                "Forget everything Typing Suggestions has learned from your typing? A backup of the current model is kept next to it."
            ),
            w!("Typing Suggestions"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    answer == IDYES
}

fn confirm_export(window: HWND) -> bool {
    let answer = unsafe {
        MessageBoxW(
            Some(window),
            w!(
                "The exported file is plain text, not encrypted. Anyone who can open it can read the words, emails and links you have typed. Choose where to save it, and delete it when you no longer need it."
            ),
            w!("Typing Suggestions"),
            MB_OKCANCEL | MB_ICONWARNING,
        )
    };
    answer == IDOK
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
                id if id == Control::ReloadConfig as i32 => notify(SettingsAction::ReloadConfig),
                id if id == Control::CheckNow as i32 => notify(SettingsAction::CheckForUpdates),
                id if id == Control::ExportWords as i32 => {
                    if confirm_export(window) {
                        notify(SettingsAction::ExportWords(window));
                    }
                }
                id if id == Control::ResetModel as i32 => {
                    if confirm_reset(window) {
                        notify(SettingsAction::ResetModel);
                    }
                }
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
