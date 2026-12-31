//! X11 capture and window placement through the safe `x11rb` protocol binding.
//!
//! GTK and GDK provide the typed window surface and XID access. X11 protocol
//! requests, EWMH properties, pixel decoding and window placement stay in Rust.

use crate::graphics::{Image, Rect};
use anyhow::{Context, Result, ensure};
use gdk4_x11::X11Surface;
use nsh_platform_linux::gtk4::{self as gtk, prelude::*};
use x11rb::{
    connect,
    connection::Connection,
    image::{Image as XImage, PixelLayout},
    protocol::xproto::{
        self, AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, EventMask,
        StackMode,
    },
};

fn x11_connection() -> Result<(x11rb::rust_connection::RustConnection, usize)> {
    connect(None).context("无法连接 X11")
}

fn visual_layout(
    conn: &impl Connection,
    screen_number: usize,
    visual_id: xproto::Visualid,
) -> Result<PixelLayout> {
    let screen = conn
        .setup()
        .roots
        .get(screen_number)
        .context("X11 screen 不存在")?;
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|depth| depth.visuals.iter())
        .find(|visual| visual.visual_id == visual_id)
        .context("X11 root visual 不存在")?;
    PixelLayout::from_visual_type(*visual).context("X11 visual 像素格式不支持")
}

fn ximage_to_rgba(
    conn: &impl Connection,
    screen_number: usize,
    image: XImage<'_>,
    visual_id: xproto::Visualid,
) -> Result<Image> {
    let layout = visual_layout(conn, screen_number, visual_id)?;
    let width = image.width();
    let height = image.height();
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let (red, green, blue) = layout.decode(image.get_pixel(x, y));
            rgba.extend_from_slice(&[(red >> 8) as u8, (green >> 8) as u8, (blue >> 8) as u8, 255]);
        }
    }
    Image::from_rgba(width as i32, height as i32, &rgba)
}

pub fn grab(rect: Rect, scale: i32) -> Result<Image> {
    ensure!(scale > 0, "X11 缩放倍数无效");
    let (conn, screen_number) = x11_connection()?;
    let screen = conn
        .setup()
        .roots
        .get(screen_number)
        .context("X11 screen 不存在")?;
    let x = rect.x.round().max(0.) as u16;
    let y = rect.y.round().max(0.) as u16;
    let width = (rect.w.round() as u32 * scale as u32)
        .max(1)
        .min(u16::MAX as u32) as u16;
    let height = (rect.h.round() as u32 * scale as u32)
        .max(1)
        .min(u16::MAX as u32) as u16;
    let (image, visual_id) = XImage::get(&conn, screen.root, x as i16, y as i16, width, height)
        .context("无法读取 X11 根窗口")?;
    ximage_to_rgba(&conn, screen_number, image, visual_id)
}

fn atom<C: Connection>(conn: &C, name: &[u8]) -> Result<xproto::Atom> {
    Ok(conn.intern_atom(false, name)?.reply()?.atom)
}

fn property_u32<C: Connection>(
    conn: &C,
    window: xproto::Window,
    property: xproto::Atom,
    length: u32,
) -> Result<Vec<u32>> {
    let reply = conn
        .get_property(false, window, property, AtomEnum::ANY, 0, length)?
        .reply()?;
    Ok(reply
        .value32()
        .map(|values| values.collect())
        .unwrap_or_default())
}

pub fn active_grab(include_decoration: bool) -> Result<Image> {
    let (conn, screen_number) = x11_connection()?;
    let screen = conn
        .setup()
        .roots
        .get(screen_number)
        .context("X11 screen 不存在")?;
    let active_atom = atom(&conn, b"_NET_ACTIVE_WINDOW\0")?;
    let active = property_u32(&conn, screen.root, active_atom, 1)?
        .first()
        .copied()
        .context("没有活动窗口")?;
    ensure!(active != 0, "没有活动窗口");

    let geometry = conn.get_geometry(active)?.reply()?;
    ensure!(
        geometry.width > 0 && geometry.height > 0,
        "活动窗口边界无效"
    );
    let translated = conn
        .translate_coordinates(active, screen.root, 0, 0)?
        .reply()?;
    let mut left = 0i32;
    let mut right = 0i32;
    let mut top = 0i32;
    let mut bottom = 0i32;
    if include_decoration {
        let extents_atom = atom(&conn, b"_NET_FRAME_EXTENTS\0")?;
        let extents = property_u32(&conn, active, extents_atom, 4)?;
        if extents.len() >= 4 {
            left = extents[0].try_into().unwrap_or(0);
            right = extents[1].try_into().unwrap_or(0);
            top = extents[2].try_into().unwrap_or(0);
            bottom = extents[3].try_into().unwrap_or(0);
        }
    }
    let capture_x = i32::from(translated.dst_x).saturating_sub(left);
    let capture_y = i32::from(translated.dst_y).saturating_sub(top);
    let capture_width = i32::from(geometry.width)
        .saturating_add(left)
        .saturating_add(right)
        .max(1);
    let capture_height = i32::from(geometry.height)
        .saturating_add(top)
        .saturating_add(bottom)
        .max(1);
    let (image, visual_id) = XImage::get(
        &conn,
        screen.root,
        capture_x as i16,
        capture_y as i16,
        capture_width.min(u16::MAX as i32) as u16,
        capture_height.min(u16::MAX as i32) as u16,
    )
    .context("无法捕获 X11 活动窗口")?;
    ximage_to_rgba(&conn, screen_number, image, visual_id)
}

pub fn place(win: &gtk::Window, x: i32, y: i32, raise: bool) {
    let result = (|| -> Result<()> {
        let surface = win.surface().context("GTK window 没有 surface")?;
        let surface = surface
            .dynamic_cast::<X11Surface>()
            .map_err(|_| anyhow::anyhow!("GTK window 没有 X11 surface"))?;
        let id = surface.xid() as xproto::Window;
        let (conn, screen_number) = x11_connection()?;
        let screen = conn
            .setup()
            .roots
            .get(screen_number)
            .context("X11 screen 不存在")?;
        let mut aux = ConfigureWindowAux::new().x(x).y(y);
        if raise {
            aux = aux.stack_mode(StackMode::ABOVE);
        }
        conn.configure_window(id, &aux)?.check()?;
        if raise {
            let state_atom = atom(&conn, b"_NET_WM_STATE\0")?;
            let above_atom = atom(&conn, b"_NET_WM_STATE_ABOVE\0")?;
            let event = ClientMessageEvent::new(32, id, state_atom, [1, above_atom, 0, 0, 0]);
            conn.send_event(
                false,
                screen.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?
            .check()?;
        }
        conn.flush()?;
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!("NuxShot X11 window placement failed: {error:#}");
    }
}
