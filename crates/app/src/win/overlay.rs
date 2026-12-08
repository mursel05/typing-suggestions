use std::ffi::c_void;
use std::mem::size_of;

use engine::{OverlayConfig, Rgb};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_NORMAL, GdiFlush, GetDC,
    GetTextExtentPoint32W, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, RegisterClassW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow,
    ULW_ALPHA, UpdateLayeredWindow, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::caret::CaretRect;

const CLASS_NAME: PCWSTR = w!("TypingSuggestionsOverlay");
const PADDING: i32 = 2;
const CARET_GAP: i32 = 1;
const MIN_FONT_PX: i32 = 9;
const MAX_FONT_PX: i32 = 96;

pub struct Overlay {
    hwnd: HWND,
    visible: bool,
    last_caret: Option<CaretRect>,
    font_family: Vec<u16>,
    color: Rgb,
    opacity: u8,
    font_scale: f32,
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl Overlay {
    pub fn create(config: &OverlayConfig) -> anyhow::Result<Self> {
        let instance = unsafe { GetModuleHandleW(None)? };
        let class = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        unsafe { RegisterClassW(&class) };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let mut overlay = Self {
            hwnd,
            visible: false,
            last_caret: None,
            font_family: Vec::new(),
            color: config.rgb(),
            opacity: config.opacity,
            font_scale: config.font_scale,
        };
        overlay.apply(config);
        Ok(overlay)
    }

    pub fn apply(&mut self, config: &OverlayConfig) {
        self.font_family = config.font_family.encode_utf16().chain(Some(0)).collect();
        self.color = config.rgb();
        self.opacity = config.opacity;
        self.font_scale = config.font_scale.clamp(0.4, 1.5);
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
        self.last_caret = None;
    }

    pub fn advance(&mut self, consumed: &str, text: &str) -> bool {
        let Some(caret) = self.last_caret else {
            return false;
        };
        let units: Vec<u16> = consumed.encode_utf16().collect();
        let width = unsafe { self.measure(&units, caret.height()) }.cx;
        let shifted = CaretRect {
            left: caret.left + width,
            right: caret.right + width,
            ..caret
        };
        self.show(text, shifted)
    }

    pub fn show(&mut self, text: &str, caret: CaretRect) -> bool {
        let rendered = unsafe { self.render(text, caret) };
        if rendered {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            self.visible = true;
            self.last_caret = Some(caret);
        }
        rendered
    }

    fn font_px(&self, caret_height: i32) -> i32 {
        let font_px = ((caret_height as f32) * self.font_scale).round() as i32;
        font_px.clamp(MIN_FONT_PX, MAX_FONT_PX)
    }

    unsafe fn create_font(&self, caret_height: i32) -> HFONT {
        unsafe {
            CreateFontW(
                -self.font_px(caret_height),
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
                ANTIALIASED_QUALITY,
                0,
                PCWSTR(self.font_family.as_ptr()),
            )
        }
    }

    unsafe fn measure(&self, units: &[u16], caret_height: i32) -> SIZE {
        let mut extent = SIZE::default();
        if units.is_empty() {
            return extent;
        }
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let font = self.create_font(caret_height);
            let previous_font = SelectObject(memory, HGDIOBJ(font.0));
            let _ = GetTextExtentPoint32W(memory, units, &mut extent);
            SelectObject(memory, previous_font);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
        }
        extent
    }

    unsafe fn render(&self, text: &str, caret: CaretRect) -> bool {
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.is_empty() {
            return false;
        }
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let font = self.create_font(caret.height());
            let previous_font = SelectObject(memory, HGDIOBJ(font.0));
            let mut extent = SIZE::default();
            let _ = GetTextExtentPoint32W(memory, &units, &mut extent);
            let width = extent.cx + PADDING * 2;
            let height = extent.cy.max(caret.height());

            let drawn = self
                .draw(memory, &units, width, height, extent.cy)
                .and_then(|bitmap| {
                    let destination = POINT {
                        x: caret.left + CARET_GAP - PADDING,
                        y: caret.top + (caret.height() - height) / 2,
                    };
                    let size = SIZE {
                        cx: width,
                        cy: height,
                    };
                    let source = POINT::default();
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let result = UpdateLayeredWindow(
                        self.hwnd,
                        Some(screen),
                        Some(&destination),
                        Some(&size),
                        Some(memory),
                        Some(&source),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    );
                    let _ = DeleteObject(bitmap);
                    result.ok()
                });

            SelectObject(memory, previous_font);
            let _ = DeleteObject(HGDIOBJ(font.0));
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            drawn.is_some()
        }
    }

    unsafe fn draw(
        &self,
        memory: HDC,
        units: &[u16],
        width: i32,
        height: i32,
        text_height: i32,
    ) -> Option<HGDIOBJ> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        unsafe {
            let bitmap =
                CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            if bits.is_null() {
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            let bitmap: HGDIOBJ = bitmap.into();
            SelectObject(memory, bitmap);
            let pixel_count = (width * height) as usize;
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), pixel_count);
            pixels.fill(0);

            SetBkMode(memory, TRANSPARENT);
            SetTextColor(memory, COLORREF(0x00FF_FFFF));
            let _ = TextOutW(memory, PADDING, (height - text_height) / 2, units);
            let _ = GdiFlush();

            let opacity = u32::from(self.opacity);
            let (red, green, blue) = (
                u32::from(self.color.red),
                u32::from(self.color.green),
                u32::from(self.color.blue),
            );
            for pixel in pixels.iter_mut() {
                let coverage = (*pixel & 0xFF)
                    .max((*pixel >> 8) & 0xFF)
                    .max((*pixel >> 16) & 0xFF);
                let alpha = coverage * opacity / 255;
                *pixel = (alpha << 24)
                    | ((red * alpha / 255) << 16)
                    | ((green * alpha / 255) << 8)
                    | (blue * alpha / 255);
            }
            Some(bitmap)
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
