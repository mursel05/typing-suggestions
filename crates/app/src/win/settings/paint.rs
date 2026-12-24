use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DRAW_TEXT_FORMAT,
    DeleteDC, DeleteObject, DrawTextW, FillRect, HDC, HFONT, HGDIOBJ, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArcI, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath,
    GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDrawPath, GdipFillPath, GdipSetSmoothingMode, GpBrush, GpGraphics, GpPath,
    GpPen, GpSolidFill, SmoothingModeAntiAlias, UnitPixel,
};

pub fn buffered(target: HDC, area: RECT, draw: impl FnOnce(HDC, RECT)) {
    let width = area.right - area.left;
    let height = area.bottom - area.top;
    if width <= 0 || height <= 0 {
        return;
    }
    let local = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    unsafe {
        let memory = CreateCompatibleDC(Some(target));
        let bitmap = CreateCompatibleBitmap(target, width, height);
        let previous = SelectObject(memory, HGDIOBJ(bitmap.0));
        draw(memory, local);
        let _ = BitBlt(
            target,
            area.left,
            area.top,
            width,
            height,
            Some(memory),
            0,
            0,
            SRCCOPY,
        );
        SelectObject(memory, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
    }
}

pub fn fill(hdc: HDC, area: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(hdc, &area, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));
    }
}

pub fn rounded(hdc: HDC, area: RECT, radius: i32, fill: COLORREF, border: COLORREF, stroke: i32) {
    let inset = stroke / 2;
    let diameter = (radius * 2)
        .min(area.right - area.left - 1 - inset * 2)
        .min(area.bottom - area.top - 1 - inset * 2)
        .max(1);
    let left = area.left + inset;
    let top = area.top + inset;
    let right = area.right - diameter - 1 - inset;
    let bottom = area.bottom - diameter - 1 - inset;
    unsafe {
        let mut graphics: *mut GpGraphics = std::ptr::null_mut();
        GdipCreateFromHDC(hdc, &mut graphics);
        GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
        let mut path: *mut GpPath = std::ptr::null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArcI(path, left, top, diameter, diameter, 180.0, 90.0);
        GdipAddPathArcI(path, right, top, diameter, diameter, 270.0, 90.0);
        GdipAddPathArcI(path, right, bottom, diameter, diameter, 0.0, 90.0);
        GdipAddPathArcI(path, left, bottom, diameter, diameter, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        GdipCreateSolidFill(argb(fill), &mut brush);
        GdipFillPath(graphics, brush.cast::<GpBrush>(), path);
        let mut pen: *mut GpPen = std::ptr::null_mut();
        GdipCreatePen1(argb(border), stroke as f32, UnitPixel, &mut pen);
        GdipDrawPath(graphics, pen, path);
        GdipDeletePen(pen);
        GdipDeleteBrush(brush.cast::<GpBrush>());
        GdipDeletePath(path);
        GdipDeleteGraphics(graphics);
    }
}

pub fn text(
    hdc: HDC,
    value: &str,
    mut area: RECT,
    font: HFONT,
    color: COLORREF,
    format: DRAW_TEXT_FORMAT,
) {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        let previous = SelectObject(hdc, HGDIOBJ(font.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, color);
        DrawTextW(hdc, &mut wide, &mut area, format);
        SelectObject(hdc, previous);
    }
}

fn argb(color: COLORREF) -> u32 {
    let red = color.0 & 0xff;
    let green = (color.0 >> 8) & 0xff;
    let blue = (color.0 >> 16) & 0xff;
    0xff00_0000 | (red << 16) | (green << 8) | blue
}
