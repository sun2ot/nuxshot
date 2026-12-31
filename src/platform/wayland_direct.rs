//! In-process wlroots screencopy provider.
//!
//! This provider uses `zwlr-screencopy-v1` and a wl_shm buffer. It is a
//! low-copy compatibility path for wlroots compositors and niri sessions that
//! advertise the protocol. Unsupported targets and multi-output layouts are
//! returned as `Unsupported`, allowing the host router to continue through the
//! existing grim, KWin or Portal adapters.

use super::core::{
    CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer, PlatformError, Point,
    Rect,
};
use super::sdk::CaptureProvider;
use memmap2::MmapMut;
use std::{fs::File, os::unix::io::AsFd};
use tempfile::tempfile;
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool},
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};

const WL_SHM_FORMAT_ARGB8888: wl_shm::Format = wl_shm::Format::Argb8888;
const WL_SHM_FORMAT_XRGB8888: wl_shm::Format = wl_shm::Format::Xrgb8888;

#[derive(Clone, Copy, Debug)]
struct BufferInfo {
    format: wl_shm::Format,
    width: u32,
    height: u32,
    stride: u32,
}

struct DirectState {
    shm: wl_shm::WlShm,
    info: Option<BufferInfo>,
    file: Option<File>,
    mmap: Option<MmapMut>,
    pool: Option<wl_shm_pool::WlShmPool>,
    buffer: Option<wl_buffer::WlBuffer>,
    ready: bool,
    failed: bool,
    y_invert: bool,
    damage: Option<Rect>,
    error: Option<String>,
}

impl DirectState {
    fn new(shm: wl_shm::WlShm) -> Self {
        Self {
            shm,
            info: None,
            file: None,
            mmap: None,
            pool: None,
            buffer: None,
            ready: false,
            failed: false,
            y_invert: false,
            damage: None,
            error: None,
        }
    }

    fn set_error(&mut self, detail: impl Into<String>) {
        self.error = Some(detail.into());
        self.failed = true;
    }

    fn create_shm_buffer(
        &mut self,
        format: wl_shm::Format,
        width: u32,
        height: u32,
        stride: u32,
        qh: &QueueHandle<Self>,
    ) {
        if self.info.is_some() {
            return;
        }
        if !matches!(format, WL_SHM_FORMAT_ARGB8888 | WL_SHM_FORMAT_XRGB8888) {
            return;
        }
        let size = match (stride as usize).checked_mul(height as usize) {
            Some(size) if size > 0 && size <= i32::MAX as usize => size,
            _ => {
                self.set_error("Wayland screencopy buffer size is invalid");
                return;
            }
        };
        let file = match tempfile() {
            Ok(file) => file,
            Err(error) => {
                self.set_error(format!("create Wayland shm file failed: {error}"));
                return;
            }
        };
        if let Err(error) = file.set_len(size as u64) {
            self.set_error(format!("resize Wayland shm file failed: {error}"));
            return;
        }
        let mmap = match unsafe { MmapMut::map_mut(&file) } {
            Ok(mmap) => mmap,
            Err(error) => {
                self.set_error(format!("map Wayland shm file failed: {error}"));
                return;
            }
        };
        let pool = self.shm.create_pool(file.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        self.info = Some(BufferInfo {
            format,
            width,
            height,
            stride,
        });
        self.file = Some(file);
        self.mmap = Some(mmap);
        self.pool = Some(pool);
        self.buffer = Some(buffer);
    }

    fn pixels(&self) -> Result<PixelBuffer, PlatformError> {
        let info = self.info.ok_or(PlatformError::InvalidData(
            "Wayland screencopy sent no buffer info",
        ))?;
        let mmap = self.mmap.as_ref().ok_or(PlatformError::InvalidData(
            "Wayland shm buffer is not mapped",
        ))?;
        let required = (info.stride as usize)
            .checked_mul(info.height as usize)
            .ok_or(PlatformError::InvalidData("Wayland shm size overflow"))?;
        if mmap.len() < required || info.stride < info.width.saturating_mul(4) {
            return Err(PlatformError::InvalidData(
                "Wayland shm buffer is truncated",
            ));
        }
        let mut rgba = vec![0; PixelBuffer::required_bytes(info.width, info.height)?];
        for y in 0..info.height as usize {
            let source_y = if self.y_invert {
                info.height as usize - 1 - y
            } else {
                y
            };
            let source = &mmap[source_y * info.stride as usize..];
            let target = &mut rgba[y * info.width as usize * 4..];
            for x in 0..info.width as usize {
                let source_pixel = &source[x * 4..x * 4 + 4];
                let target_pixel = &mut target[x * 4..x * 4 + 4];
                target_pixel[0] = source_pixel[2];
                target_pixel[1] = source_pixel[1];
                target_pixel[2] = source_pixel[0];
                target_pixel[3] = if info.format == WL_SHM_FORMAT_XRGB8888 {
                    255
                } else {
                    source_pixel[3]
                };
            }
        }
        PixelBuffer::new(info.width, info.height, rgba)
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for DirectState {
    fn event(
        _state: &mut Self,
        _registry: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for DirectState {
    fn event(
        state: &mut Self,
        frame: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                if let WEnum::Value(format) = format {
                    state.create_shm_buffer(format, width, height, stride, qh);
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                if let Some(buffer) = state.buffer.as_ref() {
                    frame.copy(buffer);
                } else {
                    state.set_error("Wayland screencopy did not provide a supported wl_shm buffer");
                }
            }
            zwlr_screencopy_frame_v1::Event::Flags { flags } => {
                if let WEnum::Value(flags) = flags {
                    state.y_invert = u32::from(flags) & 1 != 0;
                }
            }
            zwlr_screencopy_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => {
                let damage = Rect {
                    x: x as f64,
                    y: y as f64,
                    w: width as f64,
                    h: height as f64,
                };
                state.damage = Some(match state.damage {
                    Some(previous) => {
                        let left = previous.x.min(damage.x);
                        let top = previous.y.min(damage.y);
                        let right = previous.right().max(damage.right());
                        let bottom = previous.bottom().max(damage.bottom());
                        Rect {
                            x: left,
                            y: top,
                            w: right - left,
                            h: bottom - top,
                        }
                    }
                    None => damage,
                });
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                state.ready = true;
                frame.destroy();
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                state.failed = true;
                state.error = Some("Wayland screencopy compositor rejected the frame".into());
                frame.destroy();
            }
            zwlr_screencopy_frame_v1::Event::LinuxDmabuf { .. } => {}
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(DirectState: ignore wl_buffer::WlBuffer);
wayland_client::delegate_noop!(DirectState: ignore wl_output::WlOutput);
wayland_client::delegate_noop!(DirectState: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(DirectState: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(DirectState: ignore zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);

fn first_output(
    globals: &wayland_client::globals::GlobalList,
    qh: &QueueHandle<DirectState>,
) -> Result<wl_output::WlOutput, PlatformError> {
    let global = globals.contents().with_list(|items| {
        items
            .iter()
            .find(|global| global.interface == "wl_output")
            .cloned()
    });
    let global = global.ok_or(PlatformError::Unsupported("Wayland wl_output"))?;
    Ok(globals
        .registry()
        .bind(global.name, global.version.min(4), qh, ()))
}

fn capture_output(
    region: Option<(i32, i32, i32, i32)>,
    include_cursor: bool,
) -> Result<(PixelBuffer, Option<Rect>), PlatformError> {
    let connection = Connection::connect_to_env().map_err(|error| {
        PlatformError::Unavailable(format!("Wayland direct capture connection failed: {error}"))
    })?;
    let (globals, mut event_queue) =
        registry_queue_init::<DirectState>(&connection).map_err(|error| {
            PlatformError::Unavailable(format!("Wayland registry init failed: {error}"))
        })?;
    let qh = event_queue.handle();
    let shm = globals
        .bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())
        .map_err(|error| PlatformError::Unavailable(format!("wl_shm unavailable: {error}")))?;
    let manager = globals
        .bind::<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, _, _>(&qh, 1..=3, ())
        .map_err(|error| {
            PlatformError::Unavailable(format!("zwlr-screencopy-manager-v1 unavailable: {error}"))
        })?;
    let output = first_output(&globals, &qh)?;
    let mut state = DirectState::new(shm);
    let frame = match region {
        Some((x, y, width, height)) => manager.capture_output_region(
            i32::from(include_cursor),
            &output,
            x,
            y,
            width,
            height,
            &qh,
            (),
        ),
        None => manager.capture_output(i32::from(include_cursor), &output, &qh, ()),
    };
    super::wayland_frame::wait(&mut event_queue, &mut state, |s| s.ready || s.failed)?;
    if let Some(error) = state.error {
        return Err(PlatformError::Unavailable(error));
    }
    if !state.ready {
        return Err(PlatformError::Unavailable(
            "Wayland screencopy did not return a ready frame".into(),
        ));
    }
    drop(frame);
    Ok((state.pixels()?, state.damage))
}

pub struct WlrScreencopyCapture;

impl CaptureProvider for WlrScreencopyCapture {
    fn id(&self) -> &'static str {
        "linux-wayland/wlr-screencopy-direct"
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        crate::capture::screens()
            .map(|screens| {
                screens
                    .into_iter()
                    .map(|screen| DisplayInfo {
                        id: screen.name.clone(),
                        name: screen.name,
                        bounds: Rect {
                            x: screen.bounds.x,
                            y: screen.bounds.y,
                            w: screen.bounds.w,
                            h: screen.bounds.h,
                        },
                        scale: f64::from(screen.scale),
                    })
                    .collect()
            })
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let started = std::time::Instant::now();
        let displays = self.displays()?;
        if displays.len() != 1 {
            return Err(PlatformError::Unsupported(
                "in-process wlroots capture currently requires one output",
            ));
        }
        let display = &displays[0];
        let (region, origin, source) = match request.target {
            CaptureTarget::Desktop | CaptureTarget::Display(_) => {
                if let CaptureTarget::Display(id) = &request.target {
                    if id != &display.id {
                        return Err(PlatformError::Unavailable(format!("显示器不存在: {id}")));
                    }
                }
                (
                    None,
                    Point {
                        x: display.bounds.x,
                        y: display.bounds.y,
                    },
                    "desktop",
                )
            }
            CaptureTarget::Area(area) => {
                if area.w <= 0. || area.h <= 0. {
                    return Err(PlatformError::InvalidData("区域尺寸无效"));
                }
                let x = (area.x - display.bounds.x).round();
                let y = (area.y - display.bounds.y).round();
                (
                    Some((
                        x as i32,
                        y as i32,
                        area.w.round() as i32,
                        area.h.round() as i32,
                    )),
                    Point {
                        x: area.x,
                        y: area.y,
                    },
                    "area",
                )
            }
            CaptureTarget::Window(_) => {
                return Err(PlatformError::Unsupported(
                    "in-process wlroots capture does not provide window geometry",
                ));
            }
        };
        let (pixels, damage) = capture_output(region, request.include_cursor)?;
        crate::capture::profile_capture(
            "wlr-screencopy-direct",
            format_args!(
                "target={source} elapsed_ms={:.2} pixels={}x{} stride={} damage={}",
                started.elapsed().as_secs_f64() * 1000.,
                pixels.width,
                pixels.height,
                pixels.stride,
                damage.is_some(),
            ),
        );
        Ok(CapturedFrame {
            pixels,
            origin,
            scale: display.scale,
            source: format!("linux-wayland/wlr-screencopy-direct/{source}"),
            damage,
        })
    }
}
