use crate::window::to_wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconKind {
    Up,
    Back,
    Forward,
    Refresh,
    Tree,
    Search,
    DiskMap,
    Zip,
    Color,
    Pin,
    Roll,
    Glass,
    Settings,
    Panic,
    Play,
    Stop,
    Folder,
    File,
}

impl IconKind {
    /// Segoe Fluent Icons / Segoe MDL2 Assets PUA codepoint.
    pub const fn fluent_codepoint(self) -> u16 {
        match self {
            IconKind::Up => 0xE74A,       // Up arrow
            IconKind::Back => 0xE72B,     // Back arrow
            IconKind::Forward => 0xE72A,  // Forward arrow
            IconKind::Refresh => 0xE72C,  // Refresh
            IconKind::Tree => 0xE8FD,     // Bulleted/tree list
            IconKind::Search => 0xE721,   // Search
            IconKind::DiskMap => 0xE9D2,  // Pie/analytics
            IconKind::Zip => 0xE7B8,      // Package/archive
            IconKind::Color => 0xE790,    // Color palette
            IconKind::Pin => 0xE718,      // Pin
            IconKind::Roll => 0xE921,     // ChromeMinimize / shade
            IconKind::Glass => 0xE8A7,    // Layered panes
            IconKind::Settings => 0xE713, // Settings gear
            IconKind::Panic => 0xE7BA,    // Warning / shield
            IconKind::Play => 0xE768,     // Play
            IconKind::Stop => 0xE71A,     // Stop
            IconKind::Folder => 0xE8B7,   // Folder
            IconKind::File => 0xE8A5,     // Document
        }
    }
}

#[cfg(windows)]
use windows_sys::Win32::Foundation::RECT;
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, GetGlyphIndicesW,
    LineTo, MoveToEx, Polygon, Rectangle, RoundRect, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_NORMAL, GGI_MARK_NONEXISTING_GLYPHS,
    HDC, OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
};
#[cfg(windows)]
use windows_sys::Win32::Foundation::POINT;

#[cfg(windows)]
fn try_draw_icon_font(hdc: HDC, mut rect: RECT, cp: u16, color: u32, font_name: &str) -> bool {
    unsafe {
        let h = ((rect.bottom - rect.top).min(rect.right - rect.left) * 3 / 4).max(12);
        let face = to_wide(font_name);
        let font = CreateFontW(
            -h, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32, face.as_ptr(),
        );
        if font.is_null() {
            return false;
        }
        let old_font = SelectObject(hdc, font);
        let ch = [cp];
        let mut glyph = [0xFFFFu16];
        let count = GetGlyphIndicesW(hdc, ch.as_ptr(), 1, glyph.as_mut_ptr(), GGI_MARK_NONEXISTING_GLYPHS);
        let ok = count == 1 && glyph[0] != 0xFFFF;
        if ok {
            let old_bk = SetBkMode(hdc, TRANSPARENT as i32);
            SetTextColor(hdc, color);
            DrawTextW(hdc, ch.as_ptr(), 1, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SetBkMode(hdc, old_bk);
        }
        SelectObject(hdc, old_font);
        DeleteObject(font);
        ok
    }
}

/// Draw a crisp icon using `Segoe Fluent Icons` / `Segoe MDL2 Assets`, with clean GDI vector fallback.
#[cfg(windows)]
pub fn draw_icon_glyph(hdc: HDC, rect: RECT, kind: IconKind, color: u32) {
    let cp = kind.fluent_codepoint();
    if try_draw_icon_font(hdc, rect, cp, color, "Segoe Fluent Icons")
        || try_draw_icon_font(hdc, rect, cp, color, "Segoe MDL2 Assets")
    {
        return;
    }
    draw_vector_fallback(hdc, rect, kind, color);
}

#[cfg(windows)]
fn draw_vector_fallback(hdc: HDC, rect: RECT, kind: IconKind, color: u32) {
    unsafe {
        let w = (rect.right - rect.left).max(8);
        let h = (rect.bottom - rect.top).max(8);
        let s = w.min(h);
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let r = (s * 3 / 8).max(3);
        let stroke = (s / 10).max(1);

        let pen = CreatePen(PS_SOLID, stroke, color);
        let brush = CreateSolidBrush(color);
        let old_pen = SelectObject(hdc, pen);

        match kind {
            IconKind::Up => {
                MoveToEx(hdc, cx, cy + r, std::ptr::null_mut());
                LineTo(hdc, cx, cy - r);
                MoveToEx(hdc, cx - r * 2 / 3, cy - r / 3, std::ptr::null_mut());
                LineTo(hdc, cx, cy - r);
                LineTo(hdc, cx + r * 2 / 3, cy - r / 3);
            }
            IconKind::Back => {
                MoveToEx(hdc, cx + r, cy, std::ptr::null_mut());
                LineTo(hdc, cx - r, cy);
                MoveToEx(hdc, cx - r / 3, cy - r * 2 / 3, std::ptr::null_mut());
                LineTo(hdc, cx - r, cy);
                LineTo(hdc, cx - r / 3, cy + r * 2 / 3);
            }
            IconKind::Forward => {
                MoveToEx(hdc, cx - r, cy, std::ptr::null_mut());
                LineTo(hdc, cx + r, cy);
                MoveToEx(hdc, cx + r / 3, cy - r * 2 / 3, std::ptr::null_mut());
                LineTo(hdc, cx + r, cy);
                LineTo(hdc, cx + r / 3, cy + r * 2 / 3);
            }
            IconKind::Refresh | IconKind::Settings | IconKind::Color => {
                let null_brush = windows_sys::Win32::Graphics::Gdi::GetStockObject(
                    windows_sys::Win32::Graphics::Gdi::NULL_BRUSH as i32,
                );
                let ob = SelectObject(hdc, null_brush);
                Ellipse(hdc, cx - r, cy - r, cx + r, cy + r);
                if kind == IconKind::Settings {
                    Ellipse(hdc, cx - r / 3, cy - r / 3, cx + r / 3, cy + r / 3);
                }
                SelectObject(hdc, ob);
            }
            IconKind::Search => {
                let null_brush = windows_sys::Win32::Graphics::Gdi::GetStockObject(
                    windows_sys::Win32::Graphics::Gdi::NULL_BRUSH as i32,
                );
                let ob = SelectObject(hdc, null_brush);
                let gr = (r * 2 / 3).max(2);
                Ellipse(hdc, cx - r, cy - r, cx - r + gr * 2, cy - r + gr * 2);
                SelectObject(hdc, ob);
                MoveToEx(hdc, cx - r + gr * 2 - 1, cy - r + gr * 2 - 1, std::ptr::null_mut());
                LineTo(hdc, cx + r, cy + r);
            }
            IconKind::Play => {
                let pts = [
                    POINT { x: cx - r / 2, y: cy - r },
                    POINT { x: cx + r, y: cy },
                    POINT { x: cx - r / 2, y: cy + r },
                ];
                let ob = SelectObject(hdc, brush);
                Polygon(hdc, pts.as_ptr(), 3);
                SelectObject(hdc, ob);
            }
            IconKind::Stop => {
                let ob = SelectObject(hdc, brush);
                Rectangle(hdc, cx - r * 2 / 3, cy - r * 2 / 3, cx + r * 2 / 3, cy + r * 2 / 3);
                SelectObject(hdc, ob);
            }
            IconKind::Folder => {
                let ob = SelectObject(hdc, brush);
                RoundRect(hdc, cx - r, cy - r / 2, cx + r, cy + r * 3 / 4, 3, 3);
                Rectangle(hdc, cx - r, cy - r * 3 / 4, cx, cy - r / 2 + 2);
                SelectObject(hdc, ob);
            }
            IconKind::File | IconKind::Zip | IconKind::DiskMap | IconKind::Glass => {
                let null_brush = windows_sys::Win32::Graphics::Gdi::GetStockObject(
                    windows_sys::Win32::Graphics::Gdi::NULL_BRUSH as i32,
                );
                let ob = SelectObject(hdc, null_brush);
                RoundRect(hdc, cx - r * 3 / 4, cy - r, cx + r * 3 / 4, cy + r, 2, 2);
                SelectObject(hdc, ob);
            }
            IconKind::Tree => {
                MoveToEx(hdc, cx - r / 2, cy - r, std::ptr::null_mut());
                LineTo(hdc, cx - r / 2, cy + r);
                MoveToEx(hdc, cx - r / 2, cy - r / 2, std::ptr::null_mut());
                LineTo(hdc, cx + r / 2, cy - r / 2);
                MoveToEx(hdc, cx - r / 2, cy + r / 2, std::ptr::null_mut());
                LineTo(hdc, cx + r / 2, cy + r / 2);
            }
            IconKind::Pin => {
                let ob = SelectObject(hdc, brush);
                Ellipse(hdc, cx - r / 2, cy - r, cx + r / 2, cy);
                SelectObject(hdc, ob);
                MoveToEx(hdc, cx, cy, std::ptr::null_mut());
                LineTo(hdc, cx, cy + r);
            }
            IconKind::Roll => {
                let ob = SelectObject(hdc, brush);
                Rectangle(hdc, cx - r, cy - r / 3, cx + r, cy + r / 3);
                SelectObject(hdc, ob);
            }
            IconKind::Panic => {
                let pts = [
                    POINT { x: cx, y: cy - r },
                    POINT { x: cx + r, y: cy + r },
                    POINT { x: cx - r, y: cy + r },
                ];
                let ob = SelectObject(hdc, brush);
                Polygon(hdc, pts.as_ptr(), 3);
                SelectObject(hdc, ob);
            }
        }

        SelectObject(hdc, old_pen);
        DeleteObject(pen);
        DeleteObject(brush);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_icon_codepoints_unique() {
        let kinds = [
            IconKind::Up, IconKind::Back, IconKind::Forward, IconKind::Refresh,
            IconKind::Tree, IconKind::Search, IconKind::DiskMap, IconKind::Zip,
            IconKind::Color, IconKind::Pin, IconKind::Roll, IconKind::Glass,
            IconKind::Settings, IconKind::Panic, IconKind::Play, IconKind::Stop,
            IconKind::Folder, IconKind::File,
        ];
        let mut codes: Vec<u16> = kinds.iter().map(|k| k.fluent_codepoint()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), kinds.len());
    }
}
