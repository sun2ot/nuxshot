//! PipeWire runtime ownership through the official `pipewire` Rust bindings.
//!
//! This layer owns a main loop, context and core connection without exposing
//! PipeWire pointers to the rest of the application. Registry metadata is
//! copied into platform-neutral values, while stream negotiation and buffers
//! remain above this seam.

use super::core::PlatformError;
use memmap2::{Mmap, MmapOptions};
use pipewire::{
    context::ContextRc,
    loop_::Timeout,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{self, param::video::VideoInfoRaw, pod::Pod},
    stream::{StreamFlags, StreamRc, StreamState},
    types::ObjectType,
};
use std::{
    os::fd::OwnedFd,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub struct PipeWireConnection {
    _main_loop: MainLoopRc,
    _context: ContextRc,
    _core: pipewire::core::CoreRc,
    health: Arc<Mutex<PipeWireHealth>>,
    _core_listener: pipewire::core::Listener,
    kind: PipeWireConnectionKind,
    frame_pool: super::core::PixelBufferPool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipeWireConnectionKind {
    Default,
    PortalRemote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PipeWireSessionState {
    Created,
    Negotiating,
    Streaming,
    Disconnected,
    Recovering,
    Failed,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PipeWireHealth {
    pub state: PipeWireSessionState,
    pub detail: String,
    pub retry_count: u32,
    pub frames_captured: u64,
    pub buffers_dequeued: u64,
    pub bytes_copied: u64,
}

impl Default for PipeWireHealth {
    fn default() -> Self {
        Self {
            state: PipeWireSessionState::Created,
            detail: "PipeWire connection created".into(),
            retry_count: 0,
            frames_captured: 0,
            buffers_dequeued: 0,
            bytes_copied: 0,
        }
    }
}

/// Stable metadata copied from PipeWire registry events.
///
/// The provider never exposes PipeWire handles to the capture layer. This
/// value is safe to retain after the registry callback and is the input for
/// stream selection and geometry mapping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PipeWireNode {
    pub id: u32,
    pub media_class: Option<String>,
    pub node_name: Option<String>,
    pub node_description: Option<String>,
    pub node_id: Option<u32>,
    pub object_path: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PipeWireVideoFormat {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipeWireFrame {
    pub pixels: super::core::PixelBuffer,
    pub format: PipeWireVideoFormat,
    pub source_stride: u32,
    pub modifier: u64,
    pub node_id: u32,
    pub position: (i32, i32),
    pub logical_size: (u32, u32),
    pub scale_milli: u32,
    pub captured_at_ns: u64,
    pub source_type: Option<u32>,
    pub source_id: Option<u32>,
    pub mapping_id: Option<String>,
    pub restore_token: Option<String>,
}

struct VideoCaptureState {
    format: Option<VideoInfoRaw>,
    frame: Option<PipeWireFrame>,
    error: Option<String>,
    stream_state: Option<String>,
    empty_dequeues: u32,
    frame_pool: super::core::PixelBufferPool,
}

impl Default for VideoCaptureState {
    fn default() -> Self {
        Self {
            format: None,
            frame: None,
            error: None,
            stream_state: None,
            empty_dequeues: 0,
            frame_pool: super::core::PixelBufferPool::new(2),
        }
    }
}

enum MappedPipeWireData<'a> {
    Borrowed(&'a [u8]),
    Mapped(Mmap),
}

impl AsRef<[u8]> for MappedPipeWireData<'_> {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Mapped(bytes) => bytes,
        }
    }
}

fn map_pipewire_data<'a>(
    data: &'a mut spa::buffer::Data,
    modifier: u64,
    required_len: usize,
) -> Result<MappedPipeWireData<'a>, PlatformError> {
    let data_type = data.type_();
    let fd = data.fd();
    let maxsize = data.as_raw().maxsize as usize;
    let mapoffset = data.as_raw().mapoffset as u64;
    // A DMA-BUF may expose a non-null placeholder pointer and a tiny
    // maxsize even when its real plane is available through the fd. Prefer
    // the fd for DMA-BUF so a one-byte placeholder cannot hide the frame.
    if data_type != spa::buffer::DataType::DmaBuf {
        if let Some(bytes) = data.data() {
            return Ok(MappedPipeWireData::Borrowed(bytes));
        }
    }
    if data_type == spa::buffer::DataType::DmaBuf && modifier != 0 {
        return Err(PlatformError::Unsupported(
            "non-linear PipeWire DMA-BUF modifier requires a GPU import path",
        ));
    }
    if data_type == spa::buffer::DataType::MemPtr {
        return Err(PlatformError::Unavailable(
            "PipeWire video MemPtr data is not mapped".into(),
        ));
    }
    if !matches!(
        data_type,
        spa::buffer::DataType::MemFd | spa::buffer::DataType::DmaBuf
    ) {
        return Err(PlatformError::Unavailable(
            "PipeWire video buffer is not mapped".into(),
        ));
    }
    if fd < 0 {
        return Err(PlatformError::InvalidData(
            "PipeWire video buffer has an invalid memory fd",
        ));
    }
    let length = required_len.max(maxsize);
    if length == 0 {
        return Err(PlatformError::InvalidData(
            "PipeWire video buffer has zero mapped length",
        ));
    }
    let mapping =
        unsafe { MmapOptions::new().offset(mapoffset).len(length).map(fd) }.map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire video buffer mmap failed: {error}"))
        })?;
    Ok(MappedPipeWireData::Mapped(mapping))
}

pub(crate) struct PipeWireStreamCapture {
    _listener: pipewire::stream::StreamListener<Arc<Mutex<VideoCaptureState>>>,
    stream: StreamRc,
    main_loop: MainLoopRc,
    state: Arc<Mutex<VideoCaptureState>>,
    health: Arc<Mutex<PipeWireHealth>>,
    capture_requested: Arc<AtomicBool>,
    node_id: u32,
}

impl PipeWireStreamCapture {
    pub(crate) fn next_frame(&self, timeout: Duration) -> Result<PipeWireFrame, PlatformError> {
        {
            let mut state = self.state.lock().map_err(|_| {
                PlatformError::Unavailable("PipeWire video state lock poisoned".into())
            })?;
            state.frame = None;
            state.error = None;
        }
        self.capture_requested.store(true, Ordering::Release);

        let started = Instant::now();
        let timeout = timeout.max(Duration::from_millis(1));
        loop {
            self.main_loop
                .loop_()
                .iterate(Timeout::Finite(Duration::from_millis(20)));
            if let Ok(health) = self.health.lock() {
                if matches!(health.state, PipeWireSessionState::Disconnected) {
                    return Err(PlatformError::Unavailable(health.detail.clone()));
                }
            }
            let mut state = self.state.lock().map_err(|_| {
                PlatformError::Unavailable("PipeWire video state lock poisoned".into())
            })?;
            if let Some(error) = &state.error {
                if let Ok(mut health) = self.health.lock() {
                    if !matches!(health.state, PipeWireSessionState::Disconnected) {
                        health.state = PipeWireSessionState::Failed;
                        health.detail = error.clone();
                    }
                }
                return Err(PlatformError::Unavailable(error.clone()));
            }
            if state.frame.is_some() {
                let frame = state.frame.take().ok_or(PlatformError::Unavailable(
                    "PipeWire frame disappeared while being delivered".into(),
                ))?;
                if let Ok(mut health) = self.health.lock() {
                    health.state = PipeWireSessionState::Streaming;
                    health.detail = format!("raw frame captured from node {}", frame.node_id);
                }
                return Ok(frame);
            }
            if started.elapsed() >= timeout {
                let detail = match &state.stream_state {
                    Some(stream_state) => format!(
                        "PipeWire frame capture timed out after {} ms, node={}, stream_state={}, empty_dequeues={}",
                        timeout.as_millis(),
                        self.node_id,
                        stream_state,
                        state.empty_dequeues
                    ),
                    None => format!(
                        "PipeWire frame capture timed out after {} ms, node={}, stream_state=unknown, empty_dequeues={}",
                        timeout.as_millis(),
                        self.node_id,
                        state.empty_dequeues
                    ),
                };
                if let Ok(mut health) = self.health.lock() {
                    health.state = PipeWireSessionState::Failed;
                    health.detail = detail.clone();
                }
                return Err(PlatformError::Unavailable(detail));
            }
        }
    }
}

impl Drop for PipeWireStreamCapture {
    fn drop(&mut self) {
        let _ = self.stream.disconnect();
    }
}

impl PipeWireConnection {
    pub fn connect() -> Result<Self, PlatformError> {
        Self::connect_with(PipeWireConnectionKind::Default, |context| {
            context.connect_rc(None)
        })
    }

    /// Connect to the restricted PipeWire remote opened by xdg-desktop-portal.
    ///
    /// The official binding transfers ownership of the descriptor to
    /// `pw_context_connect_fd`, which closes it when the core disconnects or
    /// the connection fails.
    pub fn connect_fd(fd: OwnedFd) -> Result<Self, PlatformError> {
        Self::connect_with(PipeWireConnectionKind::PortalRemote, |context| {
            context.connect_fd_rc(fd, None)
        })
    }

    fn connect_with(
        kind: PipeWireConnectionKind,
        connect: impl FnOnce(&ContextRc) -> Result<pipewire::core::CoreRc, pipewire::Error>,
    ) -> Result<Self, PlatformError> {
        pipewire::init();
        let main_loop = MainLoopRc::new(None).map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire main loop 初始化失败: {error}"))
        })?;
        let context = ContextRc::new(&main_loop, None).map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire context 初始化失败: {error}"))
        })?;
        let core = connect(&context).map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire core 连接失败: {error}"))
        })?;
        let health = Arc::new(Mutex::new(PipeWireHealth::default()));
        let health_for_listener = Arc::clone(&health);
        let core_listener = core
            .add_listener_local()
            .error(move |id, seq, result, message| {
                if let Ok(mut health) = health_for_listener.lock() {
                    health.state = PipeWireSessionState::Disconnected;
                    health.detail = format!(
                        "PipeWire core error: object={id} seq={seq:?} result={result} detail={message}"
                    );
                }
            })
            .register();
        Ok(Self {
            _main_loop: main_loop,
            _context: context,
            _core: core,
            health,
            _core_listener: core_listener,
            kind,
            frame_pool: super::core::PixelBufferPool::new(4),
        })
    }

    pub const fn kind(&self) -> PipeWireConnectionKind {
        self.kind
    }

    pub fn health(&self) -> PipeWireHealth {
        self.health
            .lock()
            .map(|health| health.clone())
            .unwrap_or(PipeWireHealth {
                state: PipeWireSessionState::Failed,
                detail: "PipeWire health lock poisoned".into(),
                retry_count: 0,
                frames_captured: 0,
                buffers_dequeued: 0,
                bytes_copied: 0,
            })
    }

    #[allow(dead_code)]
    pub fn capture_node(
        &self,
        node: &PipeWireNode,
        timeout: Duration,
    ) -> Result<PipeWireFrame, PlatformError> {
        self.capture_node_with_geometry(node, timeout, (0, 0), 1.)
    }

    pub fn capture_node_with_geometry(
        &self,
        node: &PipeWireNode,
        timeout: Duration,
        position: (i32, i32),
        scale: f64,
    ) -> Result<PipeWireFrame, PlatformError> {
        self.capture_node_with_stream_metadata(node, timeout, position, (0, 0), scale)
    }

    pub fn capture_node_with_stream_metadata(
        &self,
        node: &PipeWireNode,
        timeout: Duration,
        position: (i32, i32),
        stream_size: (u32, u32),
        scale: f64,
    ) -> Result<PipeWireFrame, PlatformError> {
        let stream = self.open_stream(node, position, stream_size, scale)?;
        let frame = stream.next_frame(timeout)?;
        if let Ok(mut health) = self.health.lock() {
            health.state = PipeWireSessionState::Streaming;
            health.detail = format!("raw frame captured from node {}", frame.node_id);
        }
        Ok(frame)
    }

    pub fn open_stream(
        &self,
        node: &PipeWireNode,
        position: (i32, i32),
        stream_size: (u32, u32),
        scale: f64,
    ) -> Result<PipeWireStreamCapture, PlatformError> {
        if let Ok(mut health) = self.health.lock() {
            health.state = PipeWireSessionState::Negotiating;
            health.detail = format!("negotiating stream for node {}", node.id);
        }
        let node_id = node.node_id.unwrap_or(node.id);
        if node_id == 0 {
            return Err(PlatformError::InvalidData("PipeWire node id is invalid"));
        }
        let stream = StreamRc::new(
            self._core.clone(),
            "nuxshot-screen-capture",
            properties! {
                *pipewire::keys::MEDIA_TYPE => "Video",
                *pipewire::keys::MEDIA_CATEGORY => "Capture",
                *pipewire::keys::MEDIA_ROLE => "Screen",
            },
        )
        .map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire stream 创建失败: {error}"))
        })?;
        let mut initial_state = VideoCaptureState::default();
        initial_state.frame_pool = self.frame_pool.clone();
        let state = Arc::new(Mutex::new(initial_state));
        let capture_requested = Arc::new(AtomicBool::new(false));
        let capture_requested_for_listener = Arc::clone(&capture_requested);
        let health_for_listener = Arc::clone(&self.health);
        let listener = stream
            .add_local_listener_with_user_data(Arc::clone(&state))
            .state_changed(|_, state, _, new| {
                if let Ok(mut state) = state.lock() {
                    state.stream_state = Some(format!("{new:?}"));
                    if let StreamState::Error(error) = new {
                        state.error = Some(format!("PipeWire stream state error: {error}"));
                    }
                }
            })
            .param_changed(|_, state, id, param| {
                if id != spa::param::ParamType::Format.as_raw() {
                    return;
                }
                let Some(param) = param else {
                    return;
                };
                let Ok((media_type, media_subtype)) = spa::param::format_utils::parse_format(param)
                else {
                    return;
                };
                if media_type != spa::param::format::MediaType::Video
                    || media_subtype != spa::param::format::MediaSubtype::Raw
                {
                    return;
                }
                let mut format = VideoInfoRaw::new();
                if let Err(error) = format.parse(param) {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some(format!("PipeWire video format parse failed: {error}"));
                    }
                    return;
                }
                if let Ok(mut state) = state.lock() {
                    state.format = Some(format);
                }
            })
            .process(move |stream, state| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    if let Ok(mut state) = state.lock() {
                        state.empty_dequeues = state.empty_dequeues.saturating_add(1);
                    }
                    return;
                };
                if let Ok(mut health) = health_for_listener.lock() {
                    health.buffers_dequeued = health.buffers_dequeued.saturating_add(1);
                }
                if !capture_requested_for_listener.swap(false, Ordering::AcqRel) {
                    return;
                }
                let Some(data) = buffer.datas_mut().first_mut() else {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some("PipeWire buffer has no data plane".into());
                    }
                    return;
                };
                let data_type = data.type_();
                if !matches!(
                    data_type,
                    spa::buffer::DataType::MemPtr
                        | spa::buffer::DataType::MemFd
                        | spa::buffer::DataType::DmaBuf
                ) {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some(format!(
                            "PipeWire data type {data_type:?} cannot be mapped by this provider"
                        ));
                    }
                    return;
                }
                let format = state
                    .lock()
                    .ok()
                    .and_then(|state| state.format)
                    .ok_or_else(|| "PipeWire delivered a frame before video format".to_owned());
                let format = match format {
                    Ok(format) => format,
                    Err(error) => {
                        if let Ok(mut state) = state.lock() {
                            state.error = Some(error);
                        }
                        return;
                    }
                };
                let modifier = format.modifier();
                let Some(video_format) = convert_video_format(format.format()) else {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some(format!(
                            "PipeWire negotiated unsupported video format {:?}",
                            format.format()
                        ));
                    }
                    return;
                };
                let width = format.size().width;
                let height = format.size().height;
                let (chunk_offset, chunk_size, stride) = {
                    let chunk = data.chunk();
                    (
                        chunk.offset() as usize,
                        chunk.size() as usize,
                        chunk.stride(),
                    )
                };
                if stride <= 0 {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some("PipeWire video buffer stride is invalid".into());
                    }
                    return;
                }
                let Some(expected_len) = (stride as usize).checked_mul(height as usize) else {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some("PipeWire video frame size overflow".into());
                    }
                    return;
                };
                let maxsize = data.as_raw().maxsize as usize;
                let offset = if maxsize > 0 {
                    chunk_offset % maxsize
                } else {
                    chunk_offset
                };
                // Some real ScreenCast streams expose a short chunk marker
                // while the mapped plane contains the complete negotiated
                // frame. The negotiated dimensions and stride are the
                // authoritative byte range once the data plane can cover it.
                let can_cover_frame = data_type == spa::buffer::DataType::DmaBuf
                    || maxsize == 0
                    || maxsize.saturating_sub(offset) >= expected_len;
                let size = if chunk_size < expected_len && can_cover_frame {
                    expected_len
                } else {
                    chunk_size.min(expected_len)
                };
                let Some(end) = offset.checked_add(size) else {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some("PipeWire video buffer range overflow".into());
                    }
                    return;
                };
                let mapped = match map_pipewire_data(data, modifier, end) {
                    Ok(mapped) => mapped,
                    Err(error) => {
                        if let Ok(mut state) = state.lock() {
                            state.error = Some(error.to_string());
                        }
                        return;
                    }
                };
                let bytes = mapped.as_ref();
                if end > bytes.len() {
                    if let Ok(mut state) = state.lock() {
                        state.error = Some("PipeWire video chunk exceeds mapped buffer".into());
                    }
                    return;
                }
                let Ok(mut state) = state.lock() else {
                    return;
                };
                let Ok(pixels) = convert_video_frame_into(
                    format.format(),
                    width,
                    height,
                    stride as u32,
                    &bytes[offset..end],
                    &mut state.frame_pool,
                ) else {
                    state.error = Some(format!(
                        "PipeWire video frame conversion failed for {:?} {}x{} stride={} bytes={} expected={} data_type={data_type:?} maxsize={} offset={} modifier={} mapped={}",
                        format.format(),
                        width,
                        height,
                        stride,
                        size,
                        expected_len,
                        maxsize,
                        offset,
                        modifier,
                        bytes.len()
                    ));
                    return;
                };
                if let Ok(mut health) = health_for_listener.lock() {
                    health.frames_captured = health.frames_captured.saturating_add(1);
                    health.bytes_copied =
                        health.bytes_copied.saturating_add(pixels.rgba.len() as u64);
                }
                state.frame = Some(PipeWireFrame {
                    pixels,
                    format: video_format,
                    source_stride: stride as u32,
                    modifier: format.modifier(),
                    node_id,
                    position,
                    logical_size: if stream_size.0 > 0 && stream_size.1 > 0 {
                        stream_size
                    } else {
                        (width, height)
                    },
                    scale_milli: scale_to_milli(scale),
                    captured_at_ns: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|value| value.as_nanos().min(u64::MAX as u128) as u64)
                        .unwrap_or_default(),
                    source_type: None,
                    source_id: None,
                    mapping_id: None,
                    restore_token: None,
                });
            })
            .register()
            .map_err(|error| {
                PlatformError::Unavailable(format!("PipeWire stream listener failed: {error}"))
            })?;
        let pod_bytes =
            video_format_pod((stream_size.0 > 0 && stream_size.1 > 0).then_some(stream_size))?;
        let pod = Pod::from_bytes(&pod_bytes)
            .ok_or(PlatformError::InvalidData("invalid PipeWire format POD"))?;
        let mut params = [pod];
        stream
            .connect(
                spa::utils::Direction::Input,
                Some(node_id),
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
                &mut params,
            )
            .map_err(|error| {
                PlatformError::Unavailable(format!("PipeWire stream connect failed: {error}"))
            })?;
        Ok(PipeWireStreamCapture {
            _listener: listener,
            stream,
            main_loop: self._main_loop.clone(),
            state,
            health: Arc::clone(&self.health),
            capture_requested,
            node_id,
        })
    }

    /// Enumerate the current PipeWire nodes through the official registry
    /// binding. The call owns a short-lived listener, waits for the server
    /// sync barrier, and returns copied metadata only.
    pub fn enumerate_nodes(&self, timeout: Duration) -> Result<Vec<PipeWireNode>, PlatformError> {
        let registry = self._core.get_registry_rc().map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire registry 初始化失败: {error}"))
        })?;
        let nodes = Arc::new(Mutex::new(Vec::<PipeWireNode>::new()));
        let nodes_for_listener = Arc::clone(&nodes);
        let registry_listener = registry
            .add_listener_local()
            .global(move |global| {
                if global.type_ != ObjectType::Node {
                    return;
                }
                let Some(props) = global.props.as_ref() else {
                    return;
                };
                let node = PipeWireNode {
                    id: global.id,
                    media_class: props.get("media.class").map(str::to_owned),
                    node_name: props.get("node.name").map(str::to_owned),
                    node_description: props.get("node.description").map(str::to_owned),
                    node_id: props.get("node.id").and_then(|value| value.parse().ok()),
                    object_path: props.get("object.path").map(str::to_owned),
                };
                if let Ok(mut items) = nodes_for_listener.lock() {
                    items.push(node);
                }
            })
            .register();

        let synchronized = Arc::new(AtomicBool::new(false));
        let synchronized_for_listener = Arc::clone(&synchronized);
        let core_listener = self
            ._core
            .add_listener_local()
            .done(move |_, _| {
                synchronized_for_listener.store(true, Ordering::Release);
            })
            .register();
        self._core.sync(0).map_err(|error| {
            PlatformError::Unavailable(format!("PipeWire registry sync failed: {error}"))
        })?;

        let started = Instant::now();
        let timeout = timeout.max(Duration::from_millis(1));
        while !synchronized.load(Ordering::Acquire) && started.elapsed() < timeout {
            let remaining = timeout.saturating_sub(started.elapsed());
            self._main_loop
                .loop_()
                .iterate(Timeout::Finite(remaining.min(Duration::from_millis(25))));
        }
        drop(core_listener);
        drop(registry_listener);
        if !synchronized.load(Ordering::Acquire) {
            return Err(PlatformError::Unavailable(
                "PipeWire registry sync timed out".into(),
            ));
        }
        let mut result = nodes
            .lock()
            .map_err(|_| PlatformError::Unavailable("PipeWire node list lock poisoned".into()))?
            .clone();
        result.sort_by_key(|node| node.id);
        Ok(result)
    }
}

fn video_format_pod(desired_size: Option<(u32, u32)>) -> Result<Vec<u8>, PlatformError> {
    let size_property = match desired_size.filter(|(width, height)| *width > 0 && *height > 0) {
        Some((width, height)) => spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Enum,
            Rectangle,
            spa::utils::Rectangle { width, height },
            spa::utils::Rectangle { width, height }
        ),
        None => spa::pod::property!(
            spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            spa::utils::Rectangle {
                width: 1,
                height: 1
            },
            spa::utils::Rectangle {
                width: 8192,
                height: 8192
            }
        ),
    };
    let object = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaType,
            Id,
            spa::param::format::MediaType::Video
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::MediaSubtype,
            Id,
            spa::param::format::MediaSubtype::Raw
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRx,
            spa::param::video::VideoFormat::BGRA,
            spa::param::video::VideoFormat::RGBx,
            spa::param::video::VideoFormat::RGBA
        ),
        size_property,
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 60, denom: 1 }
        ),
        spa::pod::property!(
            spa::param::format::FormatProperties::VideoModifier,
            spa::pod::Value::Choice(spa::pod::ChoiceValue::Long(spa::utils::Choice(
                spa::utils::ChoiceFlags::empty(),
                spa::utils::ChoiceEnum::Enum {
                    default: 0_i64,
                    alternatives: vec![0_i64],
                },
            )))
        )
    );
    let bytes = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(object),
    )
    .map_err(|error| {
        PlatformError::Unavailable(format!("PipeWire video format serialize failed: {error}"))
    })?
    .0
    .into_inner();
    if Pod::from_bytes(&bytes).is_none() {
        return Err(PlatformError::Unavailable(
            "PipeWire video format pod is truncated or malformed".into(),
        ));
    }
    Ok(bytes)
}

fn convert_video_format(format: spa::param::video::VideoFormat) -> Option<PipeWireVideoFormat> {
    match format {
        spa::param::video::VideoFormat::BGRx => Some(PipeWireVideoFormat::Bgrx),
        spa::param::video::VideoFormat::BGRA => Some(PipeWireVideoFormat::Bgra),
        spa::param::video::VideoFormat::RGBx => Some(PipeWireVideoFormat::Rgbx),
        spa::param::video::VideoFormat::RGBA => Some(PipeWireVideoFormat::Rgba),
        _ => None,
    }
}

#[cfg(test)]
fn convert_video_frame(
    format: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
    stride: u32,
    bytes: &[u8],
) -> Result<super::core::PixelBuffer, PlatformError> {
    let mut pool = super::core::PixelBufferPool::new(1);
    convert_video_frame_into(format, width, height, stride, bytes, &mut pool)
}

fn convert_video_frame_into(
    format: spa::param::video::VideoFormat,
    width: u32,
    height: u32,
    stride: u32,
    bytes: &[u8],
    pool: &mut super::core::PixelBufferPool,
) -> Result<super::core::PixelBuffer, PlatformError> {
    let format =
        convert_video_format(format).ok_or(PlatformError::Unsupported("PipeWire video format"))?;
    if width == 0 || height == 0 {
        return Err(PlatformError::InvalidData(
            "PipeWire video dimensions are zero",
        ));
    }
    let row_bytes = width
        .checked_mul(4)
        .ok_or(PlatformError::InvalidData("PipeWire video row overflow"))?;
    if stride < row_bytes {
        return Err(PlatformError::InvalidData(
            "PipeWire video stride is too small",
        ));
    }
    let required = (stride as usize)
        .checked_mul(height as usize)
        .ok_or(PlatformError::InvalidData("PipeWire video buffer overflow"))?;
    if bytes.len() < required {
        return Err(PlatformError::InvalidData(
            "PipeWire video buffer is truncated",
        ));
    }
    let mut pixels = pool.acquire(width, height)?;
    for y in 0..height as usize {
        let source = &bytes[y * stride as usize..];
        let target = &mut pixels.rgba[y * row_bytes as usize..];
        for x in 0..width as usize {
            let input = &source[x * 4..x * 4 + 4];
            let output = &mut target[x * 4..x * 4 + 4];
            match format {
                PipeWireVideoFormat::Bgrx => {
                    output.copy_from_slice(&[input[2], input[1], input[0], 255]);
                }
                PipeWireVideoFormat::Bgra => {
                    output.copy_from_slice(&[input[2], input[1], input[0], input[3]]);
                }
                PipeWireVideoFormat::Rgbx => {
                    output.copy_from_slice(&[input[0], input[1], input[2], 255]);
                }
                PipeWireVideoFormat::Rgba => output.copy_from_slice(input),
            }
        }
    }
    Ok(pixels)
}

pub(crate) fn scale_to_milli(scale: f64) -> u32 {
    if !scale.is_finite() || scale <= 0. {
        return 1000;
    }
    (scale * 1000.).round().clamp(1., f64::from(u32::MAX)) as u32
}

pub fn probe_status() -> serde_json::Value {
    match PipeWireConnection::connect() {
        Ok(connection) => match connection.enumerate_nodes(Duration::from_millis(250)) {
            Ok(nodes) => serde_json::json!({
                "state": "core-connected",
                "raw_frame": "requires-portal-screencast-session",
                "connection_kind": format!("{:?}", connection.kind()),
                "node_count": nodes.len(),
                "health": connection.health(),
            }),
            Err(error) => serde_json::json!({
                "state": "registry-unavailable",
                "raw_frame": "unverified",
                "detail": error.to_string(),
                "health": connection.health(),
            }),
        },
        Err(error) => serde_json::json!({
            "state": "unavailable",
            "raw_frame": "unavailable",
            "detail": error.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bgrx_with_padded_stride_to_rgba() {
        let frame = convert_video_frame(
            spa::param::video::VideoFormat::BGRx,
            1,
            2,
            8,
            &[3, 2, 1, 0, 9, 9, 9, 9, 6, 5, 4, 0, 8, 8, 8, 8],
        )
        .unwrap();
        assert_eq!(frame.rgba, vec![1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn rejects_truncated_pipewire_buffer() {
        let error = convert_video_frame(spa::param::video::VideoFormat::RGBA, 2, 2, 8, &[0; 15])
            .unwrap_err();
        assert_eq!(
            error,
            PlatformError::InvalidData("PipeWire video buffer is truncated")
        );
    }

    #[test]
    fn converts_all_negotiated_four_byte_formats() {
        let cases = [
            (
                spa::param::video::VideoFormat::BGRx,
                [30, 20, 10, 0],
                [10, 20, 30, 255],
            ),
            (
                spa::param::video::VideoFormat::BGRA,
                [30, 20, 10, 40],
                [10, 20, 30, 40],
            ),
            (
                spa::param::video::VideoFormat::RGBx,
                [10, 20, 30, 0],
                [10, 20, 30, 255],
            ),
            (
                spa::param::video::VideoFormat::RGBA,
                [10, 20, 30, 40],
                [10, 20, 30, 40],
            ),
        ];
        for (format, source, expected) in cases {
            let frame = convert_video_frame(format, 1, 1, 4, &source).unwrap();
            assert_eq!(frame.rgba, expected);
        }
    }

    #[test]
    fn rejects_stride_smaller_than_a_row() {
        let error = convert_video_frame(spa::param::video::VideoFormat::RGBA, 2, 1, 7, &[0; 7])
            .unwrap_err();
        assert_eq!(
            error,
            PlatformError::InvalidData("PipeWire video stride is too small")
        );
    }

    #[test]
    fn rejects_dimension_and_buffer_truncation() {
        let error = convert_video_frame(
            spa::param::video::VideoFormat::RGBA,
            u32::MAX,
            2,
            u32::MAX,
            &[],
        )
        .unwrap_err();
        assert_eq!(
            error,
            PlatformError::InvalidData("PipeWire video row overflow")
        );

        let error = convert_video_frame(
            spa::param::video::VideoFormat::RGBA,
            1,
            u32::MAX,
            u32::MAX,
            &[],
        )
        .unwrap_err();
        assert_eq!(
            error,
            PlatformError::InvalidData("PipeWire video buffer is truncated")
        );
    }

    #[test]
    fn normalizes_invalid_scale_to_one() {
        assert_eq!(scale_to_milli(0.), 1000);
        assert_eq!(scale_to_milli(f64::NAN), 1000);
        assert_eq!(scale_to_milli(1.5), 1500);
    }

    #[test]
    fn builds_a_size_aware_linear_format_pod() {
        let bytes = video_format_pod(Some((1920, 1080))).unwrap();
        assert!(Pod::from_bytes(&bytes).is_some());
    }
}
