mod layout;
mod paint;
mod theme;

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DT_CENTER, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, FW_NORMAL, FW_SEMIBOLD, HDC, HFONT,
    HGDIOBJ, OUT_DEFAULT_PRECIS, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow,
};
use windows::Win32::Graphics::GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    CDDS_PREPAINT, CDIS_DISABLED, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_SKIPDEFAULT,
    DRAWITEMSTRUCT, NM_CUSTOMDRAW, NMCUSTOMDRAW,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON,
    BS_PUSHBUTTON, BS_PUSHLIKE, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow,
    GetClientRect, GetDlgItem, GetWindowTextW, HMENU, IDCANCEL, IDOK, IDYES, IsChild,
    IsDialogMessageW, IsWindow, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL, MB_YESNO, MSG,
    MessageBoxW, PostMessageW, RegisterClassW, SIZE_MINIMIZED, SW_HIDE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos, SetWindowTextW,
    ShowWindow, UIS_INITIALIZE, UISF_HIDEFOCUS, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHANGEUISTATE,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_NOTIFY,
    WM_QUERYUISTATE, WM_SETFONT, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOLORCHANGE, WNDCLASSW,
    WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_GROUP, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, w};

use engine::update::UpdateStatus;
use engine::{Language, Toggle};

use self::layout::{Command, Item, Page, Role, Size};
use self::theme::Palette;
use super::icon::{IconSize, app_icon};

const CLASS_NAME: PCWSTR = w!("TypingSuggestionsSettings");
const CHECKED: usize = 1;
const STATIC_OWNER_DRAW: u32 = 0x0D;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsValues {
    pub enabled: bool,
    pub learn: bool,
    pub base_dictionary: bool,
    pub languages: Vec<Language>,
    pub typo_correction: bool,
    pub autostart: bool,
    pub check_for_updates: bool,
}

impl SettingsValues {
    fn is_on(&self, switch: Switch) -> bool {
        match switch {
            Switch::Autostart => self.autostart,
            Switch::Language(language) => self.languages.contains(&language),
            Switch::Config(Toggle::Enabled) => self.enabled,
            Switch::Config(Toggle::Learn) => self.learn,
            Switch::Config(Toggle::BaseDictionary) => self.base_dictionary,
            Switch::Config(Toggle::TypoCorrection) => self.typo_correction,
            Switch::Config(Toggle::CheckForUpdates) => self.check_for_updates,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateView {
    pub status: UpdateStatus,
    pub installed: bool,
}

impl UpdateView {
    fn button_label(self) -> &'static str {
        if self.status.is_busy() {
            "Please wait..."
        } else if self.status.offered().is_none() {
            "Check for updates"
        } else if self.installed {
            "Install update"
        } else {
            "Download..."
        }
    }

    fn action(self) -> Option<SettingsAction> {
        if self.status.is_busy() {
            None
        } else if self.status.offered().is_some() {
            Some(SettingsAction::InstallUpdate)
        } else {
            Some(SettingsAction::CheckForUpdates)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsStats {
    pub shown: u64,
    pub accepted: u64,
    pub acceptance_percent: Option<u32>,
    pub characters_saved: u64,
    pub words_learned: usize,
}

impl SettingsStats {
    fn tile(&self, index: usize) -> String {
        let accepted = match self.acceptance_percent {
            Some(percent) => format!("{} ({percent}%)", self.accepted),
            None => self.accepted.to_string(),
        };
        match index {
            0 => format!("{}\nSuggestions shown", self.shown),
            1 => format!("{accepted}\nAccepted with Tab"),
            2 => format!("{}\nCharacters saved", self.characters_saved),
            _ => format!("{}\nWords learned", self.words_learned),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Config(Toggle),
    Autostart,
    Language(Language),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsAction {
    Set(Switch, bool),
    CheckForUpdates,
    InstallUpdate,
    ExportWords(HWND),
    ResetModel,
    ReloadConfig,
    EditConfigFile,
}

#[derive(Clone, Copy)]
struct Style {
    dpi: u32,
    palette: Palette,
    body: HFONT,
    small: HFONT,
    heading: HFONT,
}

impl Style {
    fn new(dpi: u32) -> Self {
        let font = |size: i32, weight: u32| unsafe {
            CreateFontW(
                -scale(size, dpi),
                0,
                0,
                0,
                weight as i32,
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
        Self {
            dpi,
            palette: theme::current(),
            body: font(14, FW_NORMAL.0),
            small: font(12, FW_NORMAL.0),
            heading: font(22, FW_SEMIBOLD.0),
        }
    }

    fn px(&self, value: i32) -> i32 {
        scale(value, self.dpi)
    }

    fn logical(&self, pixels: i32) -> i32 {
        pixels * 96 / self.dpi as i32
    }

    fn delete_fonts(&self) {
        for font in [self.body, self.small, self.heading] {
            let _ = unsafe { DeleteObject(HGDIOBJ(font.0)) };
        }
    }
}

thread_local! {
    static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
    static STYLE: Cell<Option<Style>> = const { Cell::new(None) };
    static PAGE: Cell<Page> = const { Cell::new(Page::General) };
    static UPDATE: Cell<UpdateView> = Cell::new(UpdateView::default());
    static GRAPHICS: Cell<Option<usize>> = const { Cell::new(None) };
    static NOTIFY: Cell<Option<(HWND, u32)>> = const { Cell::new(None) };
    static PENDING: RefCell<Vec<SettingsAction>> = const { RefCell::new(Vec::new()) };
}

pub fn take_actions() -> Vec<SettingsAction> {
    PENDING.with(|pending| std::mem::take(&mut *pending.borrow_mut()))
}

fn scale(value: i32, dpi: u32) -> i32 {
    value * dpi as i32 / 96
}

fn open_window() -> Option<HWND> {
    WINDOW
        .with(Cell::get)
        .filter(|&window| unsafe { IsWindow(Some(window)) }.as_bool())
}

pub fn open(
    controller: HWND,
    notify_message: u32,
    values: SettingsValues,
    stats: &SettingsStats,
) -> anyhow::Result<()> {
    NOTIFY.with(|notify| notify.set(Some((controller, notify_message))));
    let window = match open_window() {
        Some(window) => window,
        None => create()?,
    };
    apply_values(window, &values);
    set_stats(window, stats);
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
    }
    focus_current_page(window);
    Ok(())
}

pub fn refresh(values: &SettingsValues, stats: &SettingsStats) {
    if let Some(window) = open_window() {
        apply_values(window, values);
        set_stats(window, stats);
    }
}

pub fn update_stats(stats: &SettingsStats) {
    if let Some(window) = open_window() {
        set_stats(window, stats);
    }
}

pub fn set_update(view: UpdateView) {
    let changed = UPDATE.with(|cell| cell.replace(view)) != view;
    if changed && let Some(window) = open_window() {
        redraw(window);
    }
}

pub fn update_language_labels() {
    if let Some(window) = open_window() {
        redraw(window);
    }
}

pub fn handle_dialog_message(message: &MSG) -> bool {
    open_window().is_some_and(|window| unsafe { IsDialogMessageW(window, message) }.as_bool())
}

fn create() -> anyhow::Result<HWND> {
    let instance = unsafe { GetModuleHandleW(None)? };
    let class = WNDCLASSW {
        lpfnWndProc: Some(settings_proc),
        hInstance: instance.into(),
        lpszClassName: CLASS_NAME,
        hIcon: app_icon(IconSize::Large),
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };
    start_graphics();

    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS_NAME,
            w!("Typing Suggestions settings"),
            window_style(),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance.into()),
            None,
        )?
    };
    WINDOW.with(|cell| cell.set(Some(window)));
    PAGE.with(|page| page.set(Page::General));
    let style = Style::new(unsafe { GetDpiForWindow(window) });
    STYLE.with(|cell| cell.set(Some(style)));
    theme::apply_title_bar(window, &style.palette);

    for item in layout::items() {
        let (class, control_style) = control_style(&item);
        let visible = item.page.is_none_or(|page| page == Page::General);
        let visibility = if visible { WS_VISIBLE.0 } else { 0 };
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(item.label.as_str()),
                WINDOW_STYLE(WS_CHILD.0 | visibility | control_style),
                0,
                0,
                0,
                0,
                Some(window),
                Some(HMENU(item.id as usize as *mut _)),
                Some(instance.into()),
                None,
            )?
        };
    }
    resize(window, &style);
    place_controls(window, &style);
    unsafe {
        SendMessageW(
            window,
            WM_CHANGEUISTATE,
            Some(WPARAM(UIS_INITIALIZE as usize)),
            None,
        )
    };
    Ok(window)
}

fn focus_current_page(window: HWND) {
    let page = PAGE.with(Cell::get);
    let nav = layout::items()
        .into_iter()
        .find(|item| item.role == Role::Nav(page))
        .and_then(|item| control(window, item.id));
    if let Some(nav) = nav {
        let _ = unsafe { SetFocus(Some(nav)) };
    }
}

fn window_style() -> WINDOW_STYLE {
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN
}

fn control_style(item: &Item) -> (PCWSTR, u32) {
    let tab_stop = WS_TABSTOP.0;
    match item.role {
        Role::Nav(page) => {
            let group = if page == Page::General { WS_GROUP.0 } else { 0 };
            let style = (BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32;
            (w!("BUTTON"), style | tab_stop | group)
        }
        Role::Heading => (w!("STATIC"), STATIC_OWNER_DRAW | WS_GROUP.0),
        Role::Stat(_) => (w!("STATIC"), STATIC_OWNER_DRAW),
        Role::Switch(_) => (w!("BUTTON"), BS_AUTOCHECKBOX as u32 | tab_stop),
        Role::Action(_) | Role::Button(_) | Role::Update => {
            (w!("BUTTON"), BS_PUSHBUTTON as u32 | tab_stop)
        }
    }
}

fn resize(window: HWND, style: &Style) {
    let mut area = RECT {
        left: 0,
        top: 0,
        right: style.px(Size::DEFAULT.width),
        bottom: style.px(Size::DEFAULT.height),
    };
    unsafe {
        if AdjustWindowRectExForDpi(
            &mut area,
            window_style(),
            false,
            WINDOW_EX_STYLE::default(),
            style.dpi,
        )
        .is_ok()
        {
            let _ = SetWindowPos(
                window,
                None,
                0,
                0,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

fn client_size(window: HWND, style: &Style) -> Size {
    let mut area = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut area) };
    Size {
        width: style.logical(area.right),
        height: style.logical(area.bottom),
    }
}

fn place_controls(window: HWND, style: &Style) {
    for item in layout::items_for(client_size(window, style)) {
        let Some(control) = control(window, item.id) else {
            continue;
        };
        unsafe {
            SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(style.body.0 as usize)),
                Some(LPARAM(0)),
            );
            let _ = SetWindowPos(
                control,
                None,
                style.px(item.area.left),
                style.px(item.area.top),
                style.px(item.area.width),
                style.px(item.area.height),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

fn start_graphics() {
    if GRAPHICS.with(Cell::get).is_some() {
        return;
    }
    let input = GdiplusStartupInput {
        GdiplusVersion: 1,
        ..Default::default()
    };
    let mut token = 0;
    unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) };
    GRAPHICS.with(|cell| cell.set(Some(token)));
}

fn control(window: HWND, id: i32) -> Option<HWND> {
    unsafe { GetDlgItem(Some(window), id) }.ok()
}

fn set_checked(control: HWND, checked: bool) {
    unsafe {
        SendMessageW(
            control,
            BM_SETCHECK,
            Some(WPARAM(usize::from(checked))),
            None,
        )
    };
}

fn is_checked(control: HWND) -> bool {
    unsafe { SendMessageW(control, BM_GETCHECK, None, None) }.0 as usize == CHECKED
}

fn redraw(window: HWND) {
    let _ = unsafe {
        RedrawWindow(
            Some(window),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
        )
    };
}

fn apply_values(window: HWND, values: &SettingsValues) {
    let page = PAGE.with(Cell::get);
    for item in layout::items() {
        let Some(control) = control(window, item.id) else {
            continue;
        };
        match item.role {
            Role::Nav(target) => set_checked(control, target == page),
            Role::Switch(switch) => {
                set_checked(control, values.is_on(switch));
                if matches!(switch, Switch::Language(_)) {
                    let _ = unsafe { EnableWindow(control, values.base_dictionary) };
                }
            }
            _ => {}
        }
    }
    redraw(window);
}

fn set_stats(window: HWND, stats: &SettingsStats) {
    for item in layout::items() {
        if let Role::Stat(index) = item.role
            && let Some(control) = control(window, item.id)
        {
            let text = stats.tile(index);
            if window_text(control) != text {
                let _ = unsafe { SetWindowTextW(control, &HSTRING::from(text)) };
                redraw(control);
            }
        }
    }
}

fn window_text(control: HWND) -> String {
    let mut buffer = [0u16; 128];
    let length = unsafe { GetWindowTextW(control, &mut buffer) };
    String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or_default()])
}

fn show_page(window: HWND, page: Page) {
    PAGE.with(|cell| cell.set(page));
    for item in layout::items() {
        if let Some(target) = item.page
            && let Some(control) = control(window, item.id)
        {
            let command = if target == page { SW_SHOW } else { SW_HIDE };
            let _ = unsafe { ShowWindow(control, command) };
        }
    }
    redraw(window);
}

fn description(role: Role, checked: bool) -> &'static str {
    match role {
        Role::Switch(Switch::Config(Toggle::Enabled)) => {
            "Ghost text after the caret, Tab to accept"
        }
        Role::Switch(Switch::Autostart) => "Runs quietly in the tray",
        Role::Switch(Switch::Config(Toggle::CheckForUpdates)) => "Checks GitHub once a day",
        Role::Switch(Switch::Config(Toggle::TypoCorrection)) => {
            "Suggests a fix for a misspelled word"
        }
        Role::Switch(Switch::Config(Toggle::BaseDictionary)) => {
            "Suggest words you have not typed yet"
        }
        Role::Switch(Switch::Config(Toggle::Learn)) => "Stays on this computer",
        Role::Switch(Switch::Language(Language::ENGLISH)) => "Included",
        Role::Switch(Switch::Language(language)) => match (language.pack().is_some(), checked) {
            (true, _) => "Downloaded",
            (false, true) => "Not downloaded yet. Turn off and on to retry",
            (false, false) => "Downloads when you turn it on",
        },
        Role::Action(Command::ExportWords) => "Saves a plain text file",
        Role::Action(Command::ResetWords) => "A backup of the model is kept",
        Role::Action(Command::EditConfig) => "Opens config.toml in Notepad",
        _ => "",
    }
}

fn pill(command: Command) -> (&'static str, i32) {
    match command {
        Command::ExportWords => ("Export...", 92),
        Command::ResetWords => ("Reset...", 92),
        _ => ("Open", 92),
    }
}

struct State {
    hot: bool,
    pressed: bool,
    disabled: bool,
    focused: bool,
}

fn draw_control(style: &Style, item: &Item, control: HWND, hdc: HDC, area: RECT, state: &State) {
    let palette = &style.palette;
    let checked = is_checked(control);
    let line = style.px(1).max(1);
    paint::fill(hdc, area, palette.back);
    let single = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
    let ring = if state.focused {
        (palette.accent, line * 2)
    } else {
        (palette.line, line)
    };
    let inset = |left: i32, top: i32, right: i32, bottom: i32| RECT {
        left: area.left + style.px(left),
        top: area.top + style.px(top),
        right: area.right - style.px(right),
        bottom: area.bottom - style.px(bottom),
    };
    match item.role {
        Role::Nav(_) => {
            let back = if checked {
                palette.selected
            } else if state.hot {
                palette.hover
            } else {
                palette.back
            };
            let border = if state.focused { palette.accent } else { back };
            paint::rounded(hdc, area, style.px(5), back, border, ring.1);
            if checked {
                let mark = RECT {
                    left: area.left + style.px(8),
                    top: area.top + style.px(10),
                    right: area.left + style.px(11),
                    bottom: area.bottom - style.px(10),
                };
                paint::fill(hdc, mark, palette.accent);
            }
            let color = if checked {
                palette.selected_text
            } else {
                palette.text
            };
            paint::text(
                hdc,
                &item.label,
                inset(20, 0, 4, 0),
                style.body,
                color,
                single | DT_LEFT,
            );
        }
        Role::Heading => {
            paint::text(
                hdc,
                &item.label,
                area,
                style.heading,
                palette.text,
                single | DT_LEFT,
            );
        }
        Role::Stat(_) => {
            paint::rounded(hdc, area, style.px(6), palette.card, palette.line, line);
            let text = window_text(control);
            let (value, label) = text.split_once('\n').unwrap_or((text.as_str(), ""));
            let value_area = inset(16, 10, 8, 30);
            paint::text(
                hdc,
                value,
                value_area,
                style.heading,
                palette.text,
                single | DT_LEFT,
            );
            let label_area = inset(16, 44, 8, 8);
            paint::text(
                hdc,
                label,
                label_area,
                style.small,
                palette.subtle,
                single | DT_LEFT,
            );
        }
        Role::Button(_) => {
            let back = if state.pressed {
                palette.selected
            } else if state.hot {
                palette.hover
            } else {
                palette.button
            };
            paint::rounded(hdc, area, style.px(5), back, ring.0, ring.1);
            let color = if state.pressed {
                palette.selected_text
            } else {
                palette.text
            };
            paint::text(
                hdc,
                &item.label,
                area,
                style.body,
                color,
                single | DT_CENTER,
            );
        }
        Role::Switch(_) | Role::Action(_) | Role::Update => {
            let back = if state.hot && !state.disabled {
                palette.hover
            } else {
                palette.card
            };
            paint::rounded(hdc, area, style.px(6), back, ring.0, ring.1);
            let title_color = if state.disabled {
                palette.subtle
            } else {
                palette.text
            };
            let title = inset(16, 10, 150, 28);
            paint::text(
                hdc,
                &item.label,
                title,
                style.body,
                title_color,
                single | DT_LEFT,
            );
            let detail = inset(16, 32, 150, 8);
            let update = UPDATE.with(Cell::get);
            let detail_text = match item.role {
                Role::Update => update.status.detail(),
                role => description(role, checked).to_owned(),
            };
            paint::text(
                hdc,
                &detail_text,
                detail,
                style.small,
                palette.subtle,
                single | DT_LEFT,
            );
            match item.role {
                Role::Action(command) => {
                    let (label, width) = pill(command);
                    let color = if command == Command::ResetWords {
                        palette.danger
                    } else {
                        palette.text
                    };
                    draw_pill(style, (label, width, color), hdc, area, state.pressed);
                }
                Role::Update => {
                    let color = if update.status.is_busy() {
                        palette.subtle
                    } else {
                        palette.text
                    };
                    let pill = (update.button_label(), 136, color);
                    let pressed = state.pressed && !update.status.is_busy();
                    draw_pill(style, pill, hdc, area, pressed);
                }
                _ => draw_toggle(style, hdc, area, checked, state.disabled),
            }
        }
    }
}

fn draw_pill(
    style: &Style,
    (label, width, idle_color): (&str, i32, COLORREF),
    hdc: HDC,
    area: RECT,
    pressed: bool,
) {
    let palette = &style.palette;
    let button = RECT {
        left: area.right - style.px(16 + width),
        top: area.top + style.px(13),
        right: area.right - style.px(16),
        bottom: area.top + style.px(45),
    };
    let back = if pressed {
        palette.selected
    } else {
        palette.button
    };
    paint::rounded(
        hdc,
        button,
        style.px(5),
        back,
        palette.line,
        style.px(1).max(1),
    );
    let color = if pressed {
        palette.selected_text
    } else {
        idle_color
    };
    let format = DT_SINGLELINE | DT_VCENTER | DT_CENTER;
    paint::text(hdc, label, button, style.body, color, format);
}

fn draw_toggle(style: &Style, hdc: HDC, area: RECT, checked: bool, disabled: bool) {
    let palette = &style.palette;
    let middle = (area.top + area.bottom) / 2;
    let track = RECT {
        left: area.right - style.px(56),
        top: middle - style.px(10),
        right: area.right - style.px(16),
        bottom: middle + style.px(10),
    };
    let strong = if disabled {
        palette.subtle
    } else {
        palette.accent
    };
    let (fill, border, knob) = if checked {
        (strong, strong, palette.knob_on)
    } else {
        (palette.card, palette.subtle, palette.subtle)
    };
    paint::rounded(hdc, track, style.px(10), fill, border, style.px(1).max(1));
    let left = if checked {
        track.right - style.px(16)
    } else {
        track.left + style.px(4)
    };
    let dot = RECT {
        left,
        top: middle - style.px(6),
        right: left + style.px(12),
        bottom: middle + style.px(6),
    };
    paint::rounded(hdc, dot, style.px(6), knob, knob, 1);
}

fn draw(id: i32, control: HWND, hdc: HDC, area: RECT, mut state: State) {
    let Some(style) = STYLE.with(Cell::get) else {
        return;
    };
    let Some(item) = layout::items().into_iter().find(|item| item.id == id) else {
        return;
    };
    let cues = unsafe { SendMessageW(control, WM_QUERYUISTATE, None, None) }.0 as u32;
    state.focused &= cues & UISF_HIDEFOCUS == 0;
    paint::buffered(hdc, area, |memory, local| {
        draw_control(&style, &item, control, memory, local, &state);
    });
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

fn run(window: HWND, command: Command) {
    match command {
        Command::ExportWords => {
            if confirm_export(window) {
                notify(SettingsAction::ExportWords(window));
            }
        }
        Command::ResetWords => {
            if confirm_reset(window) {
                notify(SettingsAction::ResetModel);
            }
        }
        Command::EditConfig => notify(SettingsAction::EditConfigFile),
        Command::Reload => notify(SettingsAction::ReloadConfig),
    }
}

fn clicked(window: HWND, id: i32) {
    if id == IDCANCEL.0 {
        let _ = unsafe { DestroyWindow(window) };
        return;
    }
    if id == IDOK.0 {
        let focused = unsafe { GetFocus() };
        if unsafe { IsChild(window, focused) }.as_bool() {
            unsafe { SendMessageW(focused, BM_CLICK, None, None) };
        }
        return;
    }
    let Some(item) = layout::items().into_iter().find(|item| item.id == id) else {
        return;
    };
    match item.role {
        Role::Nav(page) => show_page(window, page),
        Role::Switch(switch) => {
            if let Some(control) = control(window, id) {
                notify(SettingsAction::Set(switch, is_checked(control)));
            }
        }
        Role::Action(command) | Role::Button(command) => run(window, command),
        Role::Update => {
            if let Some(action) = UPDATE.with(Cell::get).action() {
                notify(action);
            }
        }
        Role::Heading | Role::Stat(_) => {}
    }
}

fn erase(window: HWND, hdc: HDC) {
    let Some(style) = STYLE.with(Cell::get) else {
        return;
    };
    let mut area = RECT::default();
    if unsafe { GetClientRect(window, &mut area) }.is_ok() {
        paint::fill(hdc, area, style.palette.back);
    }
}

fn change_theme(window: HWND) {
    let Some(mut style) = STYLE.with(Cell::get) else {
        return;
    };
    style.palette = theme::current();
    STYLE.with(|cell| cell.set(Some(style)));
    theme::apply_title_bar(window, &style.palette);
    redraw(window);
}

fn change_dpi(window: HWND, dpi: u32, suggested: RECT) {
    let style = Style::new(dpi);
    if let Some(previous) = STYLE.with(|cell| cell.replace(Some(style))) {
        previous.delete_fonts();
    }
    let _ = unsafe {
        SetWindowPos(
            window,
            None,
            suggested.left,
            suggested.top,
            suggested.right - suggested.left,
            suggested.bottom - suggested.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    place_controls(window, &style);
    redraw(window);
}

fn custom_draw(lparam: LPARAM) -> Option<LRESULT> {
    let info = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
    if info.hdr.code != NM_CUSTOMDRAW || info.dwDrawStage != CDDS_PREPAINT {
        return None;
    }
    let has = |flag: windows::Win32::UI::Controls::NMCUSTOMDRAW_DRAW_STATE_FLAGS| {
        info.uItemState.0 & flag.0 != 0
    };
    let state = State {
        hot: has(CDIS_HOT),
        pressed: has(CDIS_SELECTED),
        disabled: has(CDIS_DISABLED),
        focused: has(CDIS_FOCUS),
    };
    draw(
        info.hdr.idFrom as i32,
        info.hdr.hwndFrom,
        info.hdc,
        info.rc,
        state,
    );
    Some(LRESULT(CDRF_SKIPDEFAULT as isize))
}

fn draw_static(lparam: LPARAM) {
    let info = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    let state = State {
        hot: false,
        pressed: false,
        disabled: false,
        focused: false,
    };
    draw(
        info.CtlID as i32,
        info.hwndItem,
        info.hDC,
        info.rcItem,
        state,
    );
}

unsafe extern "system" fn settings_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COMMAND if (wparam.0 >> 16) as u32 == BN_CLICKED => {
            clicked(window, (wparam.0 & 0xffff) as i32);
            LRESULT(0)
        }
        WM_NOTIFY => custom_draw(lparam)
            .unwrap_or_else(|| unsafe { DefWindowProcW(window, message, wparam, lparam) }),
        WM_DRAWITEM => {
            draw_static(lparam);
            LRESULT(1)
        }
        WM_ERASEBKGND => {
            erase(window, HDC(wparam.0 as *mut _));
            LRESULT(1)
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            change_theme(window);
            LRESULT(0)
        }
        WM_SIZE if wparam.0 != SIZE_MINIMIZED as usize => {
            if let Some(style) = STYLE.with(Cell::get) {
                place_controls(window, &style);
                redraw(window);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = unsafe { *(lparam.0 as *const RECT) };
            change_dpi(window, (wparam.0 & 0xffff) as u32, suggested);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(window) };
            LRESULT(0)
        }
        WM_DESTROY => {
            WINDOW.with(|cell| cell.set(None));
            if let Some(style) = STYLE.with(Cell::take) {
                style.delete_fonts();
            }
            if let Some(token) = GRAPHICS.with(Cell::take) {
                unsafe { GdiplusShutdown(token) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
