use std::mem::size_of;

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, GetSysColor, SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, w};

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub back: COLORREF,
    pub card: COLORREF,
    pub hover: COLORREF,
    pub line: COLORREF,
    pub text: COLORREF,
    pub subtle: COLORREF,
    pub button: COLORREF,
    pub selected: COLORREF,
    pub selected_text: COLORREF,
    pub accent: COLORREF,
    pub knob_on: COLORREF,
    pub danger: COLORREF,
}

const fn rgb(value: u32) -> COLORREF {
    COLORREF(((value & 0xff) << 16) | (value & 0xff00) | (value >> 16))
}

const LIGHT: Palette = Palette {
    dark: false,
    back: rgb(0xf3f3f3),
    card: rgb(0xffffff),
    hover: rgb(0xf8f8f8),
    line: rgb(0xe2e2e2),
    text: rgb(0x1b1b1b),
    subtle: rgb(0x5f5f5f),
    button: rgb(0xfbfbfb),
    selected: rgb(0xe7e7e7),
    selected_text: rgb(0x1b1b1b),
    accent: rgb(0x1f5fd0),
    knob_on: rgb(0xffffff),
    danger: rgb(0xb3261e),
};

const DARK: Palette = Palette {
    dark: true,
    back: rgb(0x202020),
    card: rgb(0x2b2b2b),
    hover: rgb(0x323232),
    line: rgb(0x3a3a3a),
    text: rgb(0xf5f5f5),
    subtle: rgb(0xb4b4b4),
    button: rgb(0x353535),
    selected: rgb(0x2f2f2f),
    selected_text: rgb(0xf5f5f5),
    accent: rgb(0x6ea8ff),
    knob_on: rgb(0x10203a),
    danger: rgb(0xff9a9a),
};

pub fn current() -> Palette {
    if high_contrast() {
        system()
    } else if apps_use_light_theme() {
        LIGHT
    } else {
        DARK
    }
}

pub fn apply_title_bar(window: HWND, palette: &Palette) {
    let dark = BOOL::from(palette.dark);
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<BOOL>() as u32,
        )
    };
}

fn system() -> Palette {
    let color = |index: SYS_COLOR_INDEX| COLORREF(unsafe { GetSysColor(index) });
    Palette {
        dark: false,
        back: color(COLOR_WINDOW),
        card: color(COLOR_WINDOW),
        hover: color(COLOR_WINDOW),
        line: color(COLOR_BTNTEXT),
        text: color(COLOR_BTNTEXT),
        subtle: color(COLOR_GRAYTEXT),
        button: color(COLOR_BTNFACE),
        selected: color(COLOR_HIGHLIGHT),
        selected_text: color(COLOR_HIGHLIGHTTEXT),
        accent: color(COLOR_HIGHLIGHT),
        knob_on: color(COLOR_HIGHLIGHTTEXT),
        danger: color(COLOR_BTNTEXT),
    }
}

fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
}

fn apps_use_light_theme() -> bool {
    let mut value = 1u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status.0 != 0 || value != 0
}
