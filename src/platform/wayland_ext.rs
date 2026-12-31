//! In-process `ext-image-copy-capture-v1` provider.
//!
//! The protocol is the modern Wayland capture path used by compositors such as
//! niri when they expose it. It submits a client-owned wl_shm buffer directly
//! to the compositor, avoiding the PNG process boundary used by grim. The
//! provider intentionally handles one output per request, matching the current
//! direct wlroots provider. The host router composes multi-output layouts or
//! falls back to Portal/PipeWire when this narrow path cannot serve a request.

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
use wayland_protocols::ext::{
    image_capture_source::v1::client::{
        ext_image_capture_source_v1, ext_output_image_capture_source_manager_v1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
        ext_image_copy_capture_session_v1,
    },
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

struct ExtState {
    shm: wl_shm::WlShm,
    info: Option<BufferInfo>,
    file: Option<File>,
    mmap: Option<MmapMut>,
    pool: Option<wl_shm_pool::WlShmPool>,
    buffer: Option<wl_buffer::WlBuffer>,
    frame: Option<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1>,
    ready: bool,
    failed: Option<String>,
    invert_y: bool,
    has_format: bool,
    damage: Option<Rect>,
}

impl ExtState {
    fn new(shm: wl_shm::WlShm) -> Self {
        Self {
            shm,
            info: None,
            file: None,
            mmap: None,
            pool: None,
            buffer: None,
            frame: None,
            ready: false,
            failed: None,
            invert_y: false,
            has_format: false,
            damage: None,
        }
    }

    fn set_error(&mut self, detail: impl Into<String>) {
        self.failed = Some(detail.into());
    }

    fn create_buffer(&mut self, qh: &QueueHandle<Self>) {
        if self.buffer.is_some() {
            return;
        }
        let Some(info) = self.info else {
            self.set_error("ext-image-copy-capture 没有返回 buffer_size 或 shm_format");
            return;
        };
        if !matches!(info.format, WL_SHM_FORMAT_ARGB8888 | WL_SHM_FORMAT_XRGB8888) {
            self.set_error("ext-image-copy-capture 没有返回受支持的 wl_shm 格式");
            return;
        }
        let Some(size) = (info.stride as usize).checked_mul(info.height as usize) else {
            self.set_error("ext-image-copy-capture buffer size overflow");
            return;
        };
        if size == 0 || size > i32::MAX as usize {
            self.set_error("ext-image-copy-capture buffer size is invalid");
            return;
        }
        let file = match tempfile() {
            Ok(file) => file,
            Err(error) => {
                self.set_error(format!(
                    "create ext-image-copy-capture shm file failed: {error}"
                ));
                return;
            }
        };
        if let Err(error) = file.set_len(size as u64) {
            self.set_error(format!(
                "resize ext-image-copy-capture shm file failed: {error}"
            ));
            return;
        }
        let mmap = match unsafe { MmapMut::map_mut(&file) } {
            Ok(mmap) => mmap,
            Err(error) => {
                self.set_error(format!(
                    "map ext-image-copy-capture shm file failed: {error}"
                ));
                return;
            }
        };
        let pool = self.shm.create_pool(file.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            info.width as i32,
            info.height as i32,
            info.stride as i32,
            info.format,
            qh,
            (),
        );
        self.file = Some(file);
        self.mmap = Some(mmap);
        self.pool = Some(pool);
        self.buffer = Some(buffer);
    }

    fn pixels(&self) -> Result<PixelBuffer, PlatformError> {
        let info = self.info.ok_or(PlatformError::InvalidData(
            "ext-image-copy-capture sent no buffer info",
        ))?;
        let mmap = self.mmap.as_ref().ok_or(PlatformError::InvalidData(
            "ext-image-copy-capture shm buffer is not mapped",
        ))?;
        let required = (info.stride as usize)
            .checked_mul(info.height as usize)
            .ok_or(PlatformError::InvalidData(
                "ext-image-copy-capture shm size overflow",
            ))?;
        if mmap.len() < required || info.stride < info.width.saturating_mul(4) {
            return Err(PlatformError::InvalidData(
                "ext-image-copy-capture shm buffer is truncated",
            ));
        }
        let mut rgba = vec![0; PixelBuffer::required_bytes(info.width, info.height)?];
        for y in 0..info.height as usize {
            let source_y = if self.invert_y {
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

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ExtState {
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

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, ()> for ExtState {
    fn event(
        state: &mut Self,
        session: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                if width == 0 || height == 0 {
                    state.set_error("ext-image-copy-capture returned an empty buffer size");
                    return;
                }
                let Some(stride) = width.checked_mul(4) else {
                    state.set_error("ext-image-copy-capture stride overflow");
                    return;
                };
                state.info = Some(BufferInfo {
                    format: state
                        .info
                        .map(|info| info.format)
                        .unwrap_or(WL_SHM_FORMAT_XRGB8888),
                    width,
                    height,
                    stride,
                });
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat { format } => {
                if let WEnum::Value(format) = format {
                    if matches!(format, WL_SHM_FORMAT_ARGB8888 | WL_SHM_FORMAT_XRGB8888) {
                        state.has_format = true;
                        if let Some(info) = state.info.as_mut() {
                            info.format = format;
                        } else {
                            state.info = Some(BufferInfo {
                                format,
                                width: 0,
                                height: 0,
                                stride: 0,
                            });
                        }
                    }
                }
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                if !state.has_format {
                    state.set_error("ext-image-copy-capture requires ARGB8888 or XRGB8888 shm");
                    return;
                }
                if state.failed.is_some() || state.frame.is_some() {
                    return;
                }
                let Some(info) = state.info else {
                    state.set_error("ext-image-copy-capture ended constraints without a format");
                    return;
                };
                if info.width == 0 || info.height == 0 || info.stride == 0 {
                    state.set_error("ext-image-copy-capture ended constraints without a size");
                    return;
                }
                state.create_buffer(qh);
                let Some(buffer) = state.buffer.as_ref() else {
                    return;
                };
                let frame = session.create_frame(qh, ());
                frame.attach_buffer(buffer);
                frame.damage_buffer(0, 0, info.width as i32, info.height as i32);
                frame.capture();
                state.frame = Some(frame);
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                state.set_error("ext-image-copy-capture session stopped");
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, ()> for ExtState {
    fn event(
        state: &mut Self,
        frame: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_image_copy_capture_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => {
                if width > 0 && height > 0 {
                    let damage = Rect {
                        x: f64::from(x),
                        y: f64::from(y),
                        w: f64::from(width),
                        h: f64::from(height),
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
            }
            ext_image_copy_capture_frame_v1::Event::Transform { transform } => match transform {
                WEnum::Value(wl_output::Transform::Normal) => state.invert_y = false,
                WEnum::Value(wl_output::Transform::Flipped180) => state.invert_y = true,
                other => state.set_error(format!(
                    "ext-image-copy-capture unsupported transform {other:?}"
                )),
            },
            ext_image_copy_capture_frame_v1::Event::Ready => {
                state.ready = true;
                frame.destroy();
                state.frame = None;
            }
            ext_image_copy_capture_frame_v1::Event::Failed { reason } => {
                state.set_error(format!("ext-image-copy-capture frame failed: {reason:?}"));
                frame.destroy();
                state.frame = None;
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(ExtState: ignore wl_buffer::WlBuffer);
wayland_client::delegate_noop!(ExtState: ignore wl_output::WlOutput);
wayland_client::delegate_noop!(ExtState: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(ExtState: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(ExtState: ignore ext_image_capture_source_v1::ExtImageCaptureSourceV1);
wayland_client::delegate_noop!(ExtState: ignore ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1);
wayland_client::delegate_noop!(ExtState: ignore ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1);

fn first_output(
    globals: &wayland_client::globals::GlobalList,
    qh: &QueueHandle<ExtState>,
) -> Result<wl_output::WlOutput, PlatformError> {
    let global = globals.contents().with_list(|items| {
        items
            .iter()
            .find(|global| global.interface == "wl_output")
            .cloned()
    });
    let global = global.ok_or(PlatformError::Unsupported("Wayland wl_output"))?;
    Ok(globals.registry().bind::<wl_output::WlOutput, _, _>(
        global.name,
        global.version.min(4),
        qh,
        (),
    ))
}

fn capture_output(include_cursor: bool) -> Result<(PixelBuffer, Option<Rect>), PlatformError> {
    let connection = Connection::connect_to_env().map_err(|error| {
        PlatformError::Unavailable(format!(
            "Wayland ext-image-copy capture connection failed: {error}"
        ))
    })?;
    let (globals, mut event_queue) =
        registry_queue_init::<ExtState>(&connection).map_err(|error| {
            PlatformError::Unavailable(format!("Wayland registry init failed: {error}"))
        })?;
    let qh = event_queue.handle();
    let shm = globals
        .bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())
        .map_err(|error| PlatformError::Unavailable(format!("wl_shm unavailable: {error}")))?;
    let output = first_output(&globals, &qh)?;
    let source_manager = globals
        .bind::<ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1, _, _>(
            &qh,
            1..=1,
            (),
        )
        .map_err(|error| PlatformError::Unavailable(format!("ext output image source manager unavailable: {error}")))?;
    let copy_manager = globals
        .bind::<ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1, _, _>(
            &qh,
            1..=1,
            (),
        )
        .map_err(|error| {
            PlatformError::Unavailable(format!("ext image copy manager unavailable: {error}"))
        })?;
    let source = source_manager.create_source(&output, &qh, ());
    let options = if include_cursor {
        ext_image_copy_capture_manager_v1::Options::PaintCursors
    } else {
        ext_image_copy_capture_manager_v1::Options::empty()
    };
    let session = copy_manager.create_session(&source, options, &qh, ());
    let mut state = ExtState::new(shm);
    super::wayland_frame::wait(&mut event_queue, &mut state, |s| {
        s.ready || s.failed.is_some()
    })?;
    drop(session);
    drop(source);
    drop(source_manager);
    drop(copy_manager);
    if let Some(error) = state.failed {
        return Err(PlatformError::Unavailable(error));
    }
    if !state.ready {
        return Err(PlatformError::Unavailable(
            "ext-image-copy-capture did not return a ready frame".into(),
        ));
    }
    let pixels = state.pixels()?;
    if state.invert_y
        && let Some(damage) = &mut state.damage
    {
        damage.y = f64::from(pixels.height) - damage.bottom();
    }
    Ok((pixels, state.damage))
}

pub struct ExtImageCopyCapture;

impl CaptureProvider for ExtImageCopyCapture {
    fn id(&self) -> &'static str {
        "linux-wayland/ext-image-copy-capture"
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
        let displays = self.displays()?;
        if displays.len() != 1 {
            return Err(PlatformError::Unsupported(
                "in-process ext-image-copy capture currently requires one output",
            ));
        }
        let display = &displays[0];
        let (mut pixels, damage) = capture_output(request.include_cursor)?;
        let (origin, source) = match request.target {
            CaptureTarget::Desktop | CaptureTarget::Display(_) => {
                if let CaptureTarget::Display(id) = &request.target {
                    if id != &display.id {
                        return Err(PlatformError::Unavailable(format!("显示器不存在: {id}")));
                    }
                }
                (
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
                let scale = display.scale.max(0.001);
                let x = ((area.x - display.bounds.x) * scale).round().max(0.) as u32;
                let y = ((area.y - display.bounds.y) * scale).round().max(0.) as u32;
                let width = (area.w * scale).round().max(1.) as u32;
                let height = (area.h * scale).round().max(1.) as u32;
                pixels = pixels.crop(x, y, width, height)?;
                (
                    Point {
                        x: area.x,
                        y: area.y,
                    },
                    "area",
                )
            }
            CaptureTarget::Window(_) => {
                return Err(PlatformError::Unsupported(
                    "ext-image-copy capture does not provide window geometry",
                ));
            }
        };
        Ok(CapturedFrame {
            pixels,
            origin,
            scale: display.scale,
            source: format!("linux-wayland/ext-image-copy-capture/{source}"),
            damage,
        })
    }
}
