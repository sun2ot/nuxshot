//! Root-window capture and floating-window placement for X11 sessions.
use crate::graphics::{Image, Raw, Rect};
use anyhow::{Result, ensure};
use std::ffi::c_void;
unsafe extern "C" {
    fn gdk_display_get_default() -> Raw;
    fn gdk_x11_display_get_xdisplay(display: Raw) -> Raw;
    fn gdk_x11_surface_get_xid(surface: Raw) -> u64;
    fn gtk_native_get_surface(window: Raw) -> Raw;
    fn XDefaultScreen(d: Raw) -> i32;
    fn XDefaultRootWindow(d: Raw) -> u64;
    fn XDefaultVisual(d: Raw, s: i32) -> Raw;
    fn XDisplayWidth(d: Raw, s: i32) -> i32;
    fn XDisplayHeight(d: Raw, s: i32) -> i32;
    fn XGetGeometry(
        d: Raw,
        window: u64,
        root: *mut u64,
        x: *mut i32,
        y: *mut i32,
        width: *mut u32,
        height: *mut u32,
        border: *mut u32,
        depth: *mut u32,
    ) -> i32;
    fn XGetWindowProperty(
        d: Raw,
        window: u64,
        property: u64,
        offset: i64,
        length: i64,
        delete: i32,
        request_type: u64,
        actual_type: *mut u64,
        actual_format: *mut i32,
        item_count: *mut u64,
        bytes_after: *mut u64,
        value: *mut *mut u8,
    ) -> i32;
    fn XTranslateCoordinates(
        d: Raw,
        source: u64,
        target: u64,
        source_x: i32,
        source_y: i32,
        target_x: *mut i32,
        target_y: *mut i32,
        child: *mut u64,
    ) -> i32;
    fn XFree(value: *mut c_void) -> i32;
    fn XMoveWindow(d: Raw, id: u64, x: i32, y: i32) -> i32;
    fn XInternAtom(d: Raw, name: *const i8, only: i32) -> u64;
    fn XSendEvent(d: Raw, target: u64, propagate: i32, mask: i64, event: *const u64) -> i32;
    fn XFlush(d: Raw) -> i32;
    fn cairo_xlib_surface_create(d: Raw, id: u64, visual: Raw, w: i32, h: i32) -> Raw;
    fn cairo_surface_status(s: Raw) -> i32;
    fn cairo_surface_destroy(s: Raw);
}
pub fn grab(r: Rect, scale: i32) -> Result<Image> {
    let mut image = Image::new(r.w as i32 * scale, r.h as i32 * scale)?;
    unsafe {
        let d = gdk_x11_display_get_xdisplay(gdk_display_get_default());
        let s = XDefaultScreen(d);
        let root = cairo_xlib_surface_create(
            d,
            XDefaultRootWindow(d),
            XDefaultVisual(d, s),
            XDisplayWidth(d, s),
            XDisplayHeight(d, s),
        );
        let status = cairo_surface_status(root);
        image
            .canvas()
            .surface(root, -r.x * scale as f64, -r.y * scale as f64, false);
        cairo_surface_destroy(root);
        ensure!(status == 0, "无法读取 X11 根窗口");
    }
    Ok(image)
}

pub fn active_grab(include_decoration: bool) -> Result<Image> {
    unsafe {
        let d = gdk_x11_display_get_xdisplay(gdk_display_get_default());
        let root = XDefaultRootWindow(d);
        let atom = XInternAtom(d, c"_NET_ACTIVE_WINDOW".as_ptr(), 0);
        let mut actual_type = 0;
        let mut actual_format = 0;
        let mut item_count = 0;
        let mut bytes_after = 0;
        let mut value = std::ptr::null_mut();
        ensure!(
            XGetWindowProperty(
                d,
                root,
                atom,
                0,
                1,
                0,
                0,
                &mut actual_type,
                &mut actual_format,
                &mut item_count,
                &mut bytes_after,
                &mut value,
            ) == 0
                && actual_format == 32
                && item_count > 0
                && !value.is_null(),
            "无法读取 X11 活动窗口"
        );
        let window = *(value as *const u64);
        XFree(value.cast());
        ensure!(window != 0, "没有活动窗口");

        let mut geometry_root = 0;
        let mut _x = 0;
        let mut _y = 0;
        let mut width = 0;
        let mut height = 0;
        let mut border = 0;
        let mut depth = 0;
        ensure!(
            XGetGeometry(
                d,
                window,
                &mut geometry_root,
                &mut _x,
                &mut _y,
                &mut width,
                &mut height,
                &mut border,
                &mut depth,
            ) != 0
                && width > 0
                && height > 0,
            "无法读取 X11 活动窗口边界"
        );
        let mut root_x = 0;
        let mut root_y = 0;
        let mut child = 0;
        ensure!(
            XTranslateCoordinates(d, window, root, 0, 0, &mut root_x, &mut root_y, &mut child,)
                != 0,
            "无法转换 X11 活动窗口坐标"
        );
        let mut left = 0;
        let mut right = 0;
        let mut top = 0;
        let mut bottom = 0;
        if include_decoration {
            let extents = XInternAtom(d, c"_NET_FRAME_EXTENTS".as_ptr(), 0);
            let mut actual_type = 0;
            let mut actual_format = 0;
            let mut item_count = 0;
            let mut bytes_after = 0;
            let mut value = std::ptr::null_mut();
            let status = XGetWindowProperty(
                d,
                window,
                extents,
                0,
                4,
                0,
                0,
                &mut actual_type,
                &mut actual_format,
                &mut item_count,
                &mut bytes_after,
                &mut value,
            );
            if status == 0 && actual_format == 32 && item_count >= 4 && !value.is_null() {
                let values = value as *const u64;
                left = (*values).try_into().unwrap_or(0);
                right = (*values.add(1)).try_into().unwrap_or(0);
                top = (*values.add(2)).try_into().unwrap_or(0);
                bottom = (*values.add(3)).try_into().unwrap_or(0);
            }
            if !value.is_null() {
                XFree(value.cast());
            }
        }
        let capture_x = root_x - left;
        let capture_y = root_y - top;
        let capture_width = i32::try_from(width)
            .unwrap_or(i32::MAX)
            .saturating_add(left)
            .saturating_add(right)
            .max(1);
        let capture_height = i32::try_from(height)
            .unwrap_or(i32::MAX)
            .saturating_add(top)
            .saturating_add(bottom)
            .max(1);
        grab(
            Rect {
                x: capture_x.into(),
                y: capture_y.into(),
                w: capture_width.into(),
                h: capture_height.into(),
            },
            1,
        )
    }
}
pub fn place(win: Raw, x: i32, y: i32, raise: bool) {
    unsafe {
        let surface = gtk_native_get_surface(win);
        if surface.is_null() {
            return;
        }
        let id = gdk_x11_surface_get_xid(surface);
        let d = gdk_x11_display_get_xdisplay(gdk_display_get_default());
        XMoveWindow(d, id, x, y);
        if raise {
            // XClientMessageEvent on LP64, EWMH _NET_WM_STATE_ADD.
            let mut msg = [0u64; 24];
            msg[0] = 33;
            msg[3] = d as u64;
            msg[4] = id;
            msg[5] = XInternAtom(d, c"_NET_WM_STATE".as_ptr(), 0);
            msg[6] = 32;
            msg[7] = 1;
            msg[8] = XInternAtom(d, c"_NET_WM_STATE_ABOVE".as_ptr(), 0);
            msg[10] = 1;
            XSendEvent(
                d,
                XDefaultRootWindow(d),
                0,
                (1 << 20) | (1 << 19),
                msg.as_ptr(),
            );
        }
        XFlush(d);
    }
}
