use crate::graphics::{Image, Raw, Rect, rect};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashMap, ffi::CStr, io::Read, os::unix::net::UnixStream, process::Command,
    time::Duration,
};
use zbus::{
    blocking::{Connection, connection::Builder},
    zvariant::{Fd, OwnedValue, Value},
};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Geometry {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
unsafe extern "C" {
    fn gdk_display_get_default() -> Raw;
    fn gdk_display_get_monitors(display: Raw) -> Raw;
    fn g_list_model_get_n_items(list: Raw) -> u32;
    fn g_list_model_get_item(list: Raw, index: u32) -> Raw;
    fn gdk_monitor_get_geometry(monitor: Raw, g: *mut Geometry);
    fn gdk_monitor_get_connector(monitor: Raw) -> *const i8;
    fn gdk_monitor_get_scale_factor(monitor: Raw) -> i32;
    fn gdk_x11_display_get_type() -> usize;
    fn g_type_check_instance_is_a(obj: Raw, kind: usize) -> i32;
    fn g_object_unref(obj: Raw);
}
pub struct Screen {
    pub monitor: Raw,
    pub name: String,
    pub bounds: Rect,
    pub scale: i32,
}
impl Drop for Screen {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.monitor) }
    }
}
pub fn screens() -> Result<Vec<Screen>> {
    let mut result = Vec::new();
    unsafe {
        let list = gdk_display_get_monitors(gdk_display_get_default());
        for i in 0..g_list_model_get_n_items(list) {
            let monitor = g_list_model_get_item(list, i);
            if monitor.is_null() {
                continue;
            }
            let mut g = Geometry::default();
            gdk_monitor_get_geometry(monitor, &mut g);
            let ptr = gdk_monitor_get_connector(monitor);
            let name = if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            };
            result.push(Screen {
                monitor,
                name,
                bounds: rect(g.x.into(), g.y.into(), g.w.into(), g.h.into()),
                scale: gdk_monitor_get_scale_factor(monitor),
            });
        }
    }
    ensure!(!result.is_empty(), "没有检测到显示器");
    Ok(result)
}
pub fn x11() -> bool {
    unsafe {
        g_type_check_instance_is_a(gdk_display_get_default(), gdk_x11_display_get_type()) != 0
    }
}

pub fn grim(area: Option<Rect>, include_cursor: bool) -> Result<Image> {
    let mut command = Command::new("grim");
    if include_cursor {
        command.arg("-c");
    }
    if let Some(area) = area {
        command.args([
            "-g",
            &format!(
                "{},{} {}x{}",
                area.x.round() as i32,
                area.y.round() as i32,
                area.w.round() as i32,
                area.h.round() as i32
            ),
        ]);
    }
    let output = command
        .arg("-")
        .output()
        .context("无法启动 grim Wayland 截图后端")?;
    ensure!(
        output.status.success() && !output.stdout.is_empty(),
        "grim 截图失败：{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let file = tempfile::Builder::new().suffix(".png").tempfile()?;
    std::fs::write(file.path(), output.stdout)?;
    Image::load(file.path())
}

const INTERFACE: &str = "org.kde.KWin.ScreenShot2";
const OBJECT: &str = "/org/kde/KWin/ScreenShot2";
const TIMEOUT: Duration = Duration::from_secs(5);
type Meta = HashMap<String, OwnedValue>;
fn number(info: &Meta, key: &str) -> Result<i32> {
    let v = info
        .get(key)
        .with_context(|| format!("KWin 未返回 {key}"))?;
    if let Ok(n) = i32::try_from(v) {
        return Ok(n);
    }
    if let Ok(n) = u32::try_from(v) {
        return Ok(n.try_into()?);
    }
    Ok(i64::try_from(v)?.try_into()?)
}

fn decode(info: &Meta, mut pixels: Vec<u8>) -> Result<Image> {
    let w = number(info, "width")?;
    let h = number(info, "height")?;
    let stride = number(info, "stride")?;
    let format = number(info, "format")?;
    ensure!(
        w > 0
            && h > 0
            && w <= 32767
            && h <= 32767
            && stride >= 4 * w
            && pixels.len() == stride as usize * h as usize,
        "KWin 返回的像素数据不完整"
    );
    // QImage may pad scanlines. Normalise the supported 32-bit layouts to
    // Cairo's little-endian, premultiplied BGRA representation.
    let row = w as usize * 4;
    if stride as usize != row {
        for y in 1..h as usize {
            let start = y * stride as usize;
            pixels.copy_within(start..start + row, y * row);
        }
        pixels.truncate(row * h as usize);
    }
    match format {
        4 | 5 | 6 | 16 | 17 | 18 => {
            for p in pixels.as_chunks_mut::<4>().0 {
                if format >= 16 {
                    p.swap(0, 2)
                }
                if matches!(format, 4 | 16) {
                    p[3] = 255
                }
                if matches!(format, 5 | 17) && p[3] != 255 {
                    let a = u16::from(p[3]);
                    for ch in &mut p[..3] {
                        *ch = ((u16::from(*ch) * a + 127) / 255) as u8
                    }
                }
            }
        }
        19..=22 => {
            for p in pixels.as_chunks_mut::<4>().0 {
                let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                p.copy_from_slice(&[(v >> 2) as u8, (v >> 12) as u8, (v >> 22) as u8, 255]);
                if format < 21 {
                    p.swap(0, 2)
                }
            }
        }
        _ => bail!("KWin 返回未知 QImage 像素格式 {format}"),
    }
    Image::from_bytes(w, h, &pixels)
}

pub enum Target<'a> {
    Screen(&'a str),
    Window,
    Area(Rect),
}
pub struct KWin(Connection);
impl KWin {
    pub fn connect() -> Result<Self> {
        Ok(Self(Builder::session()?.method_timeout(TIMEOUT).build()?))
    }
    pub fn grab(
        &self,
        target: Target<'_>,
        include_cursor: bool,
        include_decoration: bool,
    ) -> Result<Image> {
        let options = HashMap::from([
            ("native-resolution", Value::from(true)),
            ("include-decoration", Value::from(include_decoration)),
            (
                "include-cursor",
                Value::from(!matches!(target, Target::Area(_)) && include_cursor),
            ),
        ]);
        let (mut reader, writer) = UnixStream::pair()?;
        reader.set_read_timeout(Some(TIMEOUT))?;
        let fd = Fd::from(&writer);
        // KWin can start streaming before the reply arrives. Drain in parallel
        // so even a 4K frame cannot block the method on a full pipe.
        let read = std::thread::spawn(move || -> std::io::Result<_> {
            let mut data = Vec::new();
            reader.by_ref().take(400_000_001).read_to_end(&mut data)?;
            Ok(data)
        });
        let call = |service: &str| {
            let proxy = zbus::blocking::Proxy::new(&self.0, service, OBJECT, INTERFACE)?;
            match target {
                Target::Screen(name) => proxy.call("CaptureScreen", &(name, &options, &fd)),
                Target::Window => proxy.call("CaptureActiveWindow", &(&options, &fd)),
                Target::Area(r) => proxy.call(
                    "CaptureArea",
                    &(
                        r.x as i32, r.y as i32, r.w as u32, r.h as u32, &options, &fd,
                    ),
                ),
            }
        };
        let response: Result<Meta, zbus::Error> = match call(INTERFACE) {
            Err(e) if e.to_string().contains("ServiceUnknown") => call("org.kde.KWin"),
            other => other,
        };
        drop(fd);
        drop(writer);
        let data = read.join().map_err(|_| anyhow::anyhow!("读取截图失败"))?;
        decode(&response?, data?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kwin_padded_rgba_and_truncation() {
        let meta = Meta::from([
            ("width".into(), 1u32.into()),
            ("height".into(), 2u32.into()),
            ("format".into(), 17u32.into()),
            ("stride".into(), 8i32.into()),
        ]);
        let data = vec![1, 2, 3, 255, 0, 0, 0, 0, 255, 0, 0, 128, 0, 0, 0, 0];
        assert!(decode(&meta, data[..14].to_vec()).is_err());
        assert_eq!(
            decode(&meta, data).unwrap().pixels(),
            &[3, 2, 1, 255, 0, 0, 128, 128]
        );
    }
}
