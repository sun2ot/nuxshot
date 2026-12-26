use crate::{
    graphics::Image,
    platform::core::{PlatformError, Rect},
};
use std::ptr::{copy_nonoverlapping, null_mut};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HWND, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::*,
    },
    System::{DataExchange::*, Memory::*},
    UI::WindowsAndMessaging::*,
};

pub fn desktop() -> Rect {
    unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN) as f64,
            y: GetSystemMetrics(SM_YVIRTUALSCREEN) as f64,
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN) as f64,
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN) as f64,
        }
    }
}

pub fn active(decoration: bool) -> Result<Rect, PlatformError> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return Err(PlatformError::Unavailable("没有活动窗口".into()));
    }
    active_handle(window, decoration)
}

/// Resolve the bounds of a specific top-level window. Tray commands pass the
/// HWND that was active before the tray menu opened, since opening that menu
/// temporarily makes the hidden tray owner the foreground window.
pub fn active_handle(window: HWND, decoration: bool) -> Result<Rect, PlatformError> {
    unsafe {
        let mut bounds = RECT::default();
        if window.is_null() {
            return Err(PlatformError::Unavailable("没有活动窗口".into()));
        }
        if decoration {
            if DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut bounds).cast(),
                size_of::<RECT>() as u32,
            ) < 0
                && GetWindowRect(window, &mut bounds) == 0
            {
                return Err(PlatformError::Unavailable("无法获取窗口边界".into()));
            }
        } else {
            let mut origin = POINT::default();
            if GetClientRect(window, &mut bounds) == 0 || ClientToScreen(window, &mut origin) == 0 {
                return Err(PlatformError::Unavailable("无法获取窗口客户区".into()));
            }
            OffsetRect(&mut bounds, origin.x, origin.y);
        }
        let screen = desktop();
        let left = (bounds.left as f64).max(screen.x);
        let top = (bounds.top as f64).max(screen.y);
        let width = (bounds.right as f64).min(screen.x + screen.w) - left;
        let height = (bounds.bottom as f64).min(screen.y + screen.h) - top;
        if width <= 0. || height <= 0. {
            return Err(PlatformError::InvalidData("活动窗口尺寸无效"));
        }
        Ok(Rect {
            x: left,
            y: top,
            w: width,
            h: height,
        })
    }
}

pub fn info(image: &Image) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: image.w,
            biHeight: -image.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn draw_cursor(target: HDC, left: i32, top: i32) {
    unsafe {
        let mut cursor = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let mut icon = ICONINFO::default();
        if GetCursorInfo(&mut cursor) != 0
            && cursor.flags == CURSOR_SHOWING
            && GetIconInfo(cursor.hCursor, &mut icon) != 0
        {
            DrawIconEx(
                target,
                cursor.ptScreenPos.x - left - icon.xHotspot as i32,
                cursor.ptScreenPos.y - top - icon.yHotspot as i32,
                cursor.hCursor,
                0,
                0,
                0,
                null_mut(),
                DI_NORMAL,
            );
            DeleteObject(icon.hbmMask);
            if !icon.hbmColor.is_null() {
                DeleteObject(icon.hbmColor);
            }
        }
    }
}

pub fn grab(area: Rect, cursor: bool) -> Result<Image, PlatformError> {
    let mut image = Image::new(area.w.round() as i32, area.h.round() as i32)
        .map_err(|_| PlatformError::InvalidData("截图尺寸无效"))?;
    let (left, top) = (area.x.round() as i32, area.y.round() as i32);
    unsafe {
        let desktop = GetDC(null_mut());
        let target = CreateCompatibleDC(desktop);
        let bitmap = CreateCompatibleBitmap(desktop, image.w, image.h);
        let previous = SelectObject(target, bitmap);
        let copied = !desktop.is_null()
            && !previous.is_null()
            && BitBlt(
                target,
                0,
                0,
                image.w,
                image.h,
                desktop,
                left,
                top,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
        if copied && cursor {
            draw_cursor(target, left, top);
        }
        SelectObject(target, previous);
        let read = copied
            && GetDIBits(
                target,
                bitmap,
                0,
                image.h as u32,
                image.data.as_mut_ptr().cast(),
                &mut info(&image),
                DIB_RGB_COLORS,
            ) == image.h;
        DeleteObject(bitmap);
        DeleteDC(target);
        ReleaseDC(null_mut(), desktop);
        if !read {
            return Err(PlatformError::Unavailable("无法读取桌面像素".into()));
        }
    }
    for pixel in image.data.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Ok(image)
}

pub fn copy_text(text: &str) -> Result<(), PlatformError> {
    let value = super::wide(text);
    unsafe {
        let owner = CreateWindowExW(
            0,
            windows_sys::core::w!("STATIC"),
            null_mut(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null_mut(),
        );
        let handle = GlobalAlloc(GMEM_MOVEABLE, value.len() * 2);
        let dest = GlobalLock(handle);
        let mut copied = false;
        if !dest.is_null() {
            copy_nonoverlapping(value.as_ptr(), dest.cast(), value.len());
            GlobalUnlock(handle);
            if !owner.is_null() && OpenClipboard(owner) != 0 {
                copied = EmptyClipboard() != 0 && !SetClipboardData(13, handle).is_null();
                CloseClipboard();
            }
        }
        DestroyWindow(owner);
        if !copied {
            GlobalFree(handle);
            return Err(PlatformError::Unavailable("无法写入剪贴板".into()));
        }
    }
    Ok(())
}
