//! xdg-desktop-portal Screenshot provider.
//!
//! The portal owns compositor-sensitive selection. Desktop captures are
//! non-interactive; window requests explicitly enter the portal's interactive
//! chooser, while region requests crop a non-interactive desktop capture.

use super::{
    core::{
        CaptureRequest, CaptureTarget, CapturedFrame, DisplayInfo, PixelBuffer, PixelBufferPool,
        PlatformError, Point,
    },
    pipewire::{PipeWireConnection, PipeWireFrame, PipeWireNode, PipeWireStreamCapture},
    sdk::CaptureProvider,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Str};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const OBJECT: &str = "/org/freedesktop/portal/desktop";
const SCREENSHOT: &str = "org.freedesktop.portal.Screenshot";
const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";
const SESSION: &str = "org.freedesktop.portal.Session";

pub struct PortalCapture {
    connection: Connection,
}

/// CaptureProvider adapter for continuous ScreenCast frames. It shares the
/// Portal control-plane and PipeWire frame adapter with `screencast-probe`, so
/// the long-capture path does not reimplement node selection or pixel mapping.
pub struct PortalPipeWireCapture {
    worker: PortalPipeWireWorker,
}

enum PortalPipeWireCommand {
    Capture {
        request: CaptureRequest,
        reply: mpsc::Sender<Result<CapturedFrame, PlatformError>>,
    },
    Shutdown,
}

struct PortalPipeWireWorker {
    sender: mpsc::Sender<PortalPipeWireCommand>,
    join: Mutex<Option<thread::JoinHandle<()>>>,
}

impl PortalPipeWireWorker {
    fn start(connection: Connection) -> Result<Self, PlatformError> {
        let (sender, receiver) = mpsc::channel();
        let join = thread::Builder::new()
            .name("nuxshot-pipewire-capture".into())
            .spawn(move || portal_pipewire_worker_loop(connection, receiver))
            .map_err(|error| {
                PlatformError::Unavailable(format!("PipeWire capture worker 启动失败: {error}"))
            })?;
        Ok(Self {
            sender,
            join: Mutex::new(Some(join)),
        })
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let (reply, result) = mpsc::channel();
        self.sender
            .send(PortalPipeWireCommand::Capture { request, reply })
            .map_err(|_| PlatformError::Unavailable("PipeWire capture worker 已退出".into()))?;
        result
            .recv()
            .map_err(|_| PlatformError::Unavailable("PipeWire capture worker 未返回结果".into()))?
    }
}

impl Drop for PortalPipeWireWorker {
    fn drop(&mut self) {
        let _ = self.sender.send(PortalPipeWireCommand::Shutdown);
        let Ok(mut join) = self.join.lock() else {
            return;
        };
        if let Some(join) = join.take() {
            let _ = join.join();
        }
    }
}

impl PortalPipeWireCapture {
    pub fn connect() -> Result<Self, PlatformError> {
        let connection = zbus::block_on(Connection::session()).map_err(|error| {
            PlatformError::Unavailable(format!("portal session bus unavailable: {error}"))
        })?;
        let owned: bool = zbus::block_on(async {
            let bus = Proxy::new(
                &connection,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
            )
            .await?;
            bus.call("NameHasOwner", &(PORTAL,)).await
        })
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if !owned {
            return Err(PlatformError::Unavailable(
                "xdg-desktop-portal is not running".into(),
            ));
        }
        Ok(Self {
            worker: PortalPipeWireWorker::start(connection)?,
        })
    }
}

fn portal_pipewire_worker_loop(
    connection: Connection,
    receiver: mpsc::Receiver<PortalPipeWireCommand>,
) {
    let mut session: Option<PortalPipeWireSession> = None;
    while let Ok(command) = receiver.recv() {
        match command {
            PortalPipeWireCommand::Capture { request, reply } => {
                let result = capture_with_worker_session(&connection, &mut session, request);
                let _ = reply.send(result);
            }
            PortalPipeWireCommand::Shutdown => {
                if let Some(mut session) = session.take() {
                    let _ = session.close();
                }
                break;
            }
        }
    }
    if let Some(mut session) = session {
        let _ = session.close();
    }
}

fn capture_with_worker_session(
    connection: &Connection,
    session: &mut Option<PortalPipeWireSession>,
    request: CaptureRequest,
) -> Result<CapturedFrame, PlatformError> {
    if matches!(&request.target, CaptureTarget::Window(_)) {
        return Err(PlatformError::Unsupported(
            "Portal ScreenCast window capture requires an interactive chooser",
        ));
    }
    if session.is_none() {
        let portal = PortalScreenCast::connect(connection.clone())?;
        *session = Some(PortalPipeWireSession::new(portal));
    }
    let frame = session
        .as_mut()
        .expect("PipeWire session was created above")
        .capture_desktop_frame(Duration::from_secs(3))?;
    match request.target {
        CaptureTarget::Desktop => Ok(frame),
        CaptureTarget::Display(id) => {
            let displays = PortalCapture::displays_from_session()?;
            let display = displays
                .iter()
                .find(|display| display.id == id)
                .ok_or_else(|| PlatformError::Unavailable(format!("显示器不存在: {id}")))?;
            PortalCapture::crop_display(frame, display, &displays)
        }
        CaptureTarget::Area(area) => {
            PortalCapture::crop_area(frame, area, &PortalCapture::displays_from_session()?)
        }
        CaptureTarget::Window(_) => unreachable!(),
    }
}

/// Portal ScreenCast control-plane adapter.
///
/// This owns the Portal session and stream negotiation. The resulting
/// negotiation is handed to the PipeWire frame adapter, which performs node
/// selection, format negotiation and raw buffer mapping on the same worker
/// thread.
#[allow(dead_code)]
pub struct PortalScreenCast {
    connection: Connection,
    session: std::sync::Mutex<Option<OwnedObjectPath>>,
}

#[allow(dead_code)]
#[derive(Debug)]
pub struct ScreenCastNegotiation {
    pub session: OwnedObjectPath,
    pub streams: Vec<PortalStreamDescriptor>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PortalStreamDescriptor {
    pub node_id: u32,
    pub position: (i32, i32),
    pub size: (u32, u32),
    pub scale: f64,
    pub source_type: Option<u32>,
    pub source_id: Option<u32>,
    pub mapping_id: Option<String>,
    pub restore_token: Option<String>,
}

/// A ScreenCast session whose Portal remote has been attached to PipeWire.
///
/// This type exposes Portal stream metadata, the connection kind and a copied
/// PipeWire node snapshot. It also owns raw frame capture for the negotiated
/// streams. PipeWire handles remain private to this platform boundary.
#[allow(dead_code)]
pub struct PortalPipeWireConnection {
    pub session: OwnedObjectPath,
    pub streams: Vec<PortalStreamDescriptor>,
    active_streams: HashMap<u32, ActivePipeWireStream>,
    node_snapshot: Vec<PipeWireNode>,
    connection: PipeWireConnection,
}

struct ActivePipeWireStream {
    capture: PipeWireStreamCapture,
    position: (i32, i32),
    size: (u32, u32),
    scale_milli: u32,
}

impl ActivePipeWireStream {
    fn matches(&self, descriptor: &PortalStreamDescriptor) -> bool {
        self.position == descriptor.position
            && self.size == descriptor.size
            && self.scale_milli == super::pipewire::scale_to_milli(descriptor.scale)
    }
}

#[allow(dead_code)]
impl PortalPipeWireConnection {
    pub const fn connection_kind(&self) -> super::pipewire::PipeWireConnectionKind {
        self.connection.kind()
    }

    pub fn health(&self) -> super::pipewire::PipeWireHealth {
        self.connection.health()
    }

    /// Discover the compositor stream nodes visible on the Portal-provided
    /// PipeWire remote. The returned values contain copied metadata only.
    pub fn stream_nodes(&self) -> Result<Vec<PipeWireNode>, PlatformError> {
        self.connection
            .enumerate_nodes(std::time::Duration::from_millis(500))
    }

    pub fn capture_first_frame(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<PipeWireFrame, PlatformError> {
        let frames = self.capture_frames(timeout)?;
        frames.into_iter().next().ok_or(PlatformError::Unavailable(
            "Portal returned no ScreenCast frames".into(),
        ))
    }

    pub fn capture_frames(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<Vec<PipeWireFrame>, PlatformError> {
        if self.streams.is_empty() {
            return Err(PlatformError::Unavailable(
                "Portal returned no ScreenCast streams".into(),
            ));
        }
        if self.node_snapshot.is_empty() {
            self.node_snapshot = self.connection.enumerate_nodes(timeout)?;
        }
        let descriptors = self.streams.clone();
        descriptors
            .iter()
            .map(|descriptor| {
                let rebuild = self
                    .active_streams
                    .get(&descriptor.node_id)
                    .map(|stream| !stream.matches(descriptor))
                    .unwrap_or(true);
                if rebuild {
                    self.active_streams.remove(&descriptor.node_id);
                    let node = match select_stream_node(&self.node_snapshot, descriptor) {
                        Ok(node) => node,
                        Err(_) => {
                            // A node can disappear or be recreated during a
                            // hotplug without immediately closing the Portal
                            // session. Refresh once, then keep the original
                            // precise missing/duplicate diagnostic.
                            self.node_snapshot = self.connection.enumerate_nodes(timeout)?;
                            select_stream_node(&self.node_snapshot, descriptor)?
                        }
                    };
                    let stream = self.connection.open_stream(
                        node,
                        descriptor.position,
                        descriptor.size,
                        descriptor.scale,
                    )?;
                    self.active_streams.insert(
                        descriptor.node_id,
                        ActivePipeWireStream {
                            capture: stream,
                            position: descriptor.position,
                            size: descriptor.size,
                            scale_milli: super::pipewire::scale_to_milli(descriptor.scale),
                        },
                    );
                }
                let active = self.active_streams.get_mut(&descriptor.node_id).ok_or(
                    PlatformError::Unavailable(
                        "PipeWire stream cache lost its active stream".into(),
                    ),
                )?;
                let mut frame = match active.capture.next_frame(timeout) {
                    Ok(frame) => frame,
                    Err(error) => {
                        self.active_streams.remove(&descriptor.node_id);
                        return Err(error);
                    }
                };
                frame.source_type = descriptor.source_type;
                frame.source_id = descriptor.source_id;
                frame.mapping_id = descriptor.mapping_id.clone();
                frame.restore_token = descriptor.restore_token.clone();
                Ok(frame)
            })
            .collect()
    }

    /// Capture every Portal stream and compose it into the common frame
    /// contract. Positions are logical coordinates, including negative
    /// monitor origins. Each stream keeps its own scale while the composed
    /// buffer uses the highest scale so mixed-DPI layouts do not lose pixels.
    pub fn capture_desktop_frame(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<CapturedFrame, PlatformError> {
        compose_pipewire_frames(self.capture_frames(timeout)?)
    }
}

fn compose_pipewire_frames(frames: Vec<PipeWireFrame>) -> Result<CapturedFrame, PlatformError> {
    let mut pool = PixelBufferPool::new(3);
    compose_pipewire_frames_with_pool(frames, &mut pool)
}

fn compose_pipewire_frames_with_pool(
    frames: Vec<PipeWireFrame>,
    pool: &mut PixelBufferPool,
) -> Result<CapturedFrame, PlatformError> {
    if frames.is_empty() {
        return Err(PlatformError::Unavailable(
            "Portal returned no PipeWire frames to compose".into(),
        ));
    }
    if frames.len() == 1 {
        let frame = frames.into_iter().next().ok_or(PlatformError::Unavailable(
            "Portal returned no PipeWire frames to compose".into(),
        ))?;
        return Ok(CapturedFrame {
            pixels: frame.pixels,
            origin: Point {
                x: f64::from(frame.position.0),
                y: f64::from(frame.position.1),
            },
            scale: f64::from(frame.scale_milli) / 1000.,
            source: "linux-portal/pipewire".into(),
            damage: None,
        });
    }

    let min_x = frames
        .iter()
        .map(|frame| f64::from(frame.position.0))
        .fold(f64::INFINITY, f64::min);
    let min_y = frames
        .iter()
        .map(|frame| f64::from(frame.position.1))
        .fold(f64::INFINITY, f64::min);
    let scale = frames
        .iter()
        .map(|frame| f64::from(frame.scale_milli) / 1000.)
        .filter(|value| value.is_finite() && *value > 0.)
        .fold(1., f64::max);

    let mut placements = Vec::with_capacity(frames.len());
    let mut width = 0_u32;
    let mut height = 0_u32;
    for frame in frames {
        let x = ((f64::from(frame.position.0) - min_x) * scale)
            .round()
            .max(0.);
        let y = ((f64::from(frame.position.1) - min_y) * scale)
            .round()
            .max(0.);
        if x > f64::from(u32::MAX) || y > f64::from(u32::MAX) {
            return Err(PlatformError::InvalidData(
                "PipeWire multi-display placement overflows",
            ));
        }
        let x = x as u32;
        let y = y as u32;
        let pixels = if frame.scale_milli == super::pipewire::scale_to_milli(scale) {
            frame.pixels
        } else {
            rescale_pipewire_pixels(&frame, scale, pool)?
        };
        let right = x
            .checked_add(pixels.width)
            .ok_or(PlatformError::InvalidData(
                "PipeWire composed width overflows",
            ))?;
        let bottom = y
            .checked_add(pixels.height)
            .ok_or(PlatformError::InvalidData(
                "PipeWire composed height overflows",
            ))?;
        width = width.max(right);
        height = height.max(bottom);
        placements.push((pixels, x, y));
    }

    let row_bytes = width.checked_mul(4).ok_or(PlatformError::InvalidData(
        "PipeWire composed stride overflows",
    ))?;
    let mut composed = pool.acquire(width, height)?;
    // resize() preserves previously written bytes when recycling allocations.
    // Gaps in a non-rectangular desktop must never expose an old capture.
    composed.rgba.fill(0);
    for (pixels, x, y) in placements {
        let source_stride = pixels.stride as usize;
        let target_stride = row_bytes as usize;
        let copy_bytes = pixels.stride as usize;
        for line in 0..pixels.height as usize {
            let source_start = line * source_stride;
            let target_start = (y as usize + line) * target_stride + x as usize * 4;
            composed.rgba[target_start..target_start + copy_bytes]
                .copy_from_slice(&pixels.rgba[source_start..source_start + copy_bytes]);
        }
        pool.release(pixels);
    }

    Ok(CapturedFrame {
        pixels: composed,
        origin: Point { x: min_x, y: min_y },
        scale,
        source: "linux-portal/pipewire".into(),
        damage: None,
    })
}

fn rescale_pipewire_pixels(
    frame: &PipeWireFrame,
    target_scale: f64,
    pool: &mut PixelBufferPool,
) -> Result<PixelBuffer, PlatformError> {
    let source_scale = f64::from(frame.scale_milli) / 1000.;
    if (source_scale - target_scale).abs() < f64::EPSILON {
        let mut pixels = pool.acquire(frame.pixels.width, frame.pixels.height)?;
        pixels.rgba.copy_from_slice(&frame.pixels.rgba);
        return Ok(pixels);
    }
    let ratio = target_scale / source_scale.max(0.001);
    let width = (f64::from(frame.pixels.width) * ratio).round();
    let height = (f64::from(frame.pixels.height) * ratio).round();
    if !(width.is_finite() && height.is_finite())
        || width <= 0.
        || height <= 0.
        || width > f64::from(u32::MAX)
        || height > f64::from(u32::MAX)
    {
        return Err(PlatformError::InvalidData(
            "PipeWire mixed-DPI rescale dimensions are invalid",
        ));
    }
    let width = width as u32;
    let height = height as u32;
    let mut pixels = pool.acquire(width, height)?;
    for y in 0..height {
        // Map the rounded destination extent onto the full source extent.
        let source_y = (u64::from(y) * u64::from(frame.pixels.height) / u64::from(height))
            .min(u64::from(frame.pixels.height - 1)) as u32;
        let source_row = (u64::from(source_y) * u64::from(frame.pixels.stride)) as usize;
        let target_row = (u64::from(y) * u64::from(width) * 4) as usize;
        for x in 0..width {
            let source_x = (u64::from(x) * u64::from(frame.pixels.width) / u64::from(width))
                .min(u64::from(frame.pixels.width - 1)) as u32;
            let source = source_row + source_x as usize * 4;
            let target = target_row + x as usize * 4;
            pixels.rgba[target..target + 4].copy_from_slice(&frame.pixels.rgba[source..source + 4]);
        }
    }
    Ok(pixels)
}

/// Stateful Portal and PipeWire owner with one bounded recovery attempt.
///
/// Recovery always repeats Start, OpenPipeWireRemote, registry discovery and
/// format negotiation. It never reuses a stale node id after disconnect or
/// monitor hotplug.
#[allow(dead_code)]
pub struct PortalPipeWireSession {
    portal: PortalScreenCast,
    remote: Option<PortalPipeWireConnection>,
    restore_token: Option<String>,
    health: super::pipewire::PipeWireHealth,
    max_retries: u32,
    frame_pool: PixelBufferPool,
}

#[allow(dead_code)]
impl PortalPipeWireSession {
    pub fn new(portal: PortalScreenCast) -> Self {
        Self {
            portal,
            remote: None,
            restore_token: None,
            health: super::pipewire::PipeWireHealth::default(),
            max_retries: 1,
            frame_pool: PixelBufferPool::new(3),
        }
    }

    pub fn health(&self) -> &super::pipewire::PipeWireHealth {
        &self.health
    }

    pub fn restore_token(&self) -> Option<&str> {
        self.restore_token.as_deref()
    }

    fn connect_remote(&mut self) -> Result<(), PlatformError> {
        self.health.state = super::pipewire::PipeWireSessionState::Negotiating;
        self.health.detail = "negotiating Portal ScreenCast session".into();
        let negotiation = self
            .portal
            .negotiate_with_restore_token(self.restore_token.as_deref())?;
        self.restore_token = negotiation
            .streams
            .iter()
            .find_map(|stream| stream.restore_token.clone())
            .or_else(|| self.restore_token.clone());
        let remote = self.portal.open_pipewire_remote(&negotiation)?;
        self.remote = Some(remote);
        self.health.state = super::pipewire::PipeWireSessionState::Created;
        self.health.detail = "Portal remote attached to PipeWire".into();
        Ok(())
    }

    pub fn capture_frames(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<Vec<PipeWireFrame>, PlatformError> {
        let mut last_error = None;
        for attempt in 0..=self.max_retries {
            if self.remote.is_none() {
                let had_restore_token = self.restore_token.is_some();
                if let Err(error) = self.connect_remote() {
                    last_error = Some(error);
                    if had_restore_token && attempt < self.max_retries {
                        self.restore_token = None;
                        self.health.detail =
                            "Portal restore token rejected, retrying with a fresh session".into();
                    }
                }
            }
            if let Some(remote) = self.remote.as_mut() {
                match remote.capture_frames(timeout) {
                    Ok(frames) => {
                        self.restore_token = frames
                            .iter()
                            .find_map(|frame| frame.restore_token.clone())
                            .or_else(|| self.restore_token.clone());
                        self.health = remote.health();
                        self.health.state = super::pipewire::PipeWireSessionState::Streaming;
                        self.health.detail = format!("captured {} PipeWire frame(s)", frames.len());
                        return Ok(frames);
                    }
                    Err(error) => last_error = Some(error),
                }
            }
            self.remote = None;
            if attempt < self.max_retries {
                self.health.state = super::pipewire::PipeWireSessionState::Recovering;
                self.health.retry_count = attempt + 1;
                self.health.detail = last_error
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "PipeWire session recovery requested".into());
                let _ = self.portal.close();
            }
        }
        let error = last_error.unwrap_or(PlatformError::Unavailable(
            "PipeWire session failed without a diagnostic".into(),
        ));
        self.health.state = super::pipewire::PipeWireSessionState::Failed;
        self.health.detail = error.to_string();
        Err(error)
    }

    pub fn capture_desktop_frame(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<CapturedFrame, PlatformError> {
        compose_pipewire_frames_with_pool(self.capture_frames(timeout)?, &mut self.frame_pool)
    }

    pub fn close(&mut self) -> Result<(), PlatformError> {
        self.remote = None;
        let result = self.portal.close();
        self.health.state = super::pipewire::PipeWireSessionState::Closed;
        self.health.detail = "Portal ScreenCast session closed".into();
        result
    }
}

fn select_stream_node<'a>(
    nodes: &'a [PipeWireNode],
    descriptor: &PortalStreamDescriptor,
) -> Result<&'a PipeWireNode, PlatformError> {
    if descriptor.node_id == 0 {
        return Err(PlatformError::InvalidData(
            "Portal ScreenCast stream has invalid node id",
        ));
    }
    let matches: Vec<_> = nodes
        .iter()
        .filter(|node| node.id == descriptor.node_id || node.node_id == Some(descriptor.node_id))
        .collect();
    match matches.as_slice() {
        [node] => Ok(node),
        [] => Err(PlatformError::Unavailable(format!(
            "PipeWire ScreenCast node {} was not found in the remote registry",
            descriptor.node_id
        ))),
        _ => Err(PlatformError::InvalidData(
            "PipeWire ScreenCast node id matched multiple registry entries",
        )),
    }
}

#[allow(dead_code)]
impl PortalScreenCast {
    pub fn connect(connection: Connection) -> Result<Self, PlatformError> {
        let owned: bool = zbus::block_on(async {
            let bus = Proxy::new(
                &connection,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
            )
            .await?;
            bus.call("NameHasOwner", &(PORTAL,)).await
        })
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if !owned {
            return Err(PlatformError::Unavailable(
                "xdg-desktop-portal is not running".into(),
            ));
        }
        Ok(Self {
            connection,
            session: std::sync::Mutex::new(None),
        })
    }

    fn session_path(
        results: &HashMap<String, OwnedVariant>,
    ) -> Result<OwnedObjectPath, PlatformError> {
        let value = results
            .get("session_handle")
            .ok_or(PlatformError::Unavailable(
                "portal response has no screencast session".into(),
            ))?
            .try_clone()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        OwnedObjectPath::try_from(value.try_clone().map_err(|error| {
            PlatformError::Unavailable(format!("portal session_handle clone failed: {error}"))
        })?)
        .or_else(|object_error| {
            String::try_from(value)
                .map_err(|string_error| {
                    PlatformError::Unavailable(format!(
                        "portal session_handle is neither object path ({object_error}) nor string ({string_error})"
                    ))
                })
                .and_then(|path| {
                    OwnedObjectPath::try_from(path).map_err(|path_error| {
                        PlatformError::Unavailable(format!(
                            "portal session_handle string is not an object path: {path_error}"
                        ))
                    })
                })
        })
    }

    fn stream_descriptors(
        results: &HashMap<String, OwnedVariant>,
    ) -> Result<Vec<PortalStreamDescriptor>, PlatformError> {
        let value = results
            .get("streams")
            .ok_or(PlatformError::Unavailable(
                "portal response has no screencast streams".into(),
            ))?
            .try_clone()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let streams: Vec<(u32, HashMap<String, OwnedVariant>)> =
            value.try_into().map_err(|error| {
                PlatformError::Unavailable(format!("invalid Portal streams: {error}"))
            })?;
        streams
            .into_iter()
            .map(|(node_id, properties)| {
                let position = properties
                    .get("position")
                    .and_then(|value| value.try_clone().ok())
                    .and_then(|value| value.try_into().ok())
                    .unwrap_or((0, 0));
                let size = properties
                    .get("size")
                    .and_then(|value| value.try_clone().ok())
                    .and_then(|value| value.try_into().ok())
                    .unwrap_or((0, 0));
                let scale = properties
                    .get("scale")
                    .and_then(|value| value.try_clone().ok())
                    .and_then(|value| value.try_into().ok())
                    .filter(|value: &f64| value.is_finite() && *value > 0.)
                    .unwrap_or(1.);
                Ok(PortalStreamDescriptor {
                    node_id,
                    position,
                    size,
                    scale,
                    source_type: properties
                        .get("source_type")
                        .and_then(|value| value.try_clone().ok())
                        .and_then(|value| value.try_into().ok()),
                    source_id: properties
                        .get("source_id")
                        .and_then(|value| value.try_clone().ok())
                        .and_then(|value| value.try_into().ok()),
                    mapping_id: properties
                        .get("mapping_id")
                        .and_then(|value| value.try_clone().ok())
                        .and_then(|value| value.try_into().ok()),
                    restore_token: properties
                        .get("restore_token")
                        .and_then(|value| value.try_clone().ok())
                        .and_then(|value| value.try_into().ok()),
                })
            })
            .collect()
    }

    pub fn negotiate(&self) -> Result<ScreenCastNegotiation, PlatformError> {
        self.negotiate_with_restore_token(None)
    }

    pub fn negotiate_with_restore_token(
        &self,
        restore_token: Option<&str>,
    ) -> Result<ScreenCastNegotiation, PlatformError> {
        let token = format!("nuxshot_screencast_request_{}", std::process::id());
        let session_token = format!("nuxshot_screencast_session_{}", std::process::id());
        let create_options = HashMap::from([
            (
                "handle_token".to_owned(),
                OwnedVariant::from(Str::from(token.as_str())),
            ),
            (
                "session_handle_token".to_owned(),
                OwnedVariant::from(Str::from(session_token.as_str())),
            ),
        ]);
        let session = Self::session_path(&super::portal_request::call(
            &self.connection,
            SCREENCAST,
            "CreateSession",
            &(create_options,),
            "portal screencast CreateSession",
        )?)?;

        let select_token = format!("{token}_select");
        let mut select_options = HashMap::from([
            (
                "handle_token".to_owned(),
                OwnedVariant::from(Str::from(select_token)),
            ),
            ("types".to_owned(), OwnedVariant::from(1_u32)),
            ("multiple".to_owned(), OwnedVariant::from(true)),
            ("persist_mode".to_owned(), OwnedVariant::from(2_u32)),
        ]);
        if let Some(restore_token) = restore_token {
            select_options.insert(
                "restore_token".to_owned(),
                OwnedVariant::from(Str::from(restore_token)),
            );
        }
        super::portal_request::call(
            &self.connection,
            SCREENCAST,
            "SelectSources",
            &(&session, select_options),
            "portal screencast SelectSources",
        )?;

        let start_token = format!("{token}_start");
        let start_options = HashMap::from([(
            "handle_token".to_owned(),
            OwnedVariant::from(Str::from(start_token)),
        )]);
        let results = super::portal_request::call(
            &self.connection,
            SCREENCAST,
            "Start",
            &(&session, "", start_options),
            "portal screencast Start",
        )?;
        let streams = Self::stream_descriptors(&results)?;
        *self.session.lock().map_err(|_| {
            PlatformError::Unavailable("portal screencast session lock poisoned".into())
        })? = Some(session.clone());
        Ok(ScreenCastNegotiation { session, streams })
    }

    /// Open the Portal-provided PipeWire remote and attach a private core to it.
    ///
    /// The returned connection is intentionally separate from `negotiate` so a
    /// caller can keep using Portal Screenshot or stop after control-plane
    /// negotiation when PipeWire is unavailable. The FD is transferred into
    /// PipeWire and is not retained by zbus after this method returns.
    /// Receive the Portal-owned PipeWire descriptor and transfer ownership to
    /// the caller. This is the isolated control-plane seam and deliberately
    /// does not perform a PipeWire handshake.
    pub fn open_pipewire_remote_fd(
        &self,
        negotiation: &ScreenCastNegotiation,
    ) -> Result<zbus::OwnedFd, PlatformError> {
        let options: HashMap<String, OwnedVariant> = HashMap::new();
        zbus::block_on(async {
            let proxy = Proxy::new(&self.connection, PORTAL, OBJECT, SCREENCAST).await?;
            proxy
                .call("OpenPipeWireRemote", &(&negotiation.session, options))
                .await
        })
        .map_err(|error| {
            PlatformError::Unavailable(format!(
                "portal screencast OpenPipeWireRemote failed: {error}"
            ))
        })
    }

    pub fn open_pipewire_remote(
        &self,
        negotiation: &ScreenCastNegotiation,
    ) -> Result<PortalPipeWireConnection, PlatformError> {
        let fd = self.open_pipewire_remote_fd(negotiation)?;
        let connection = PipeWireConnection::connect_fd(fd.into()).map_err(|error| {
            PlatformError::Unavailable(format!(
                "Portal PipeWire remote core connection failed: {error}"
            ))
        })?;
        Ok(PortalPipeWireConnection {
            session: negotiation.session.clone(),
            streams: negotiation.streams.clone(),
            active_streams: HashMap::new(),
            node_snapshot: Vec::new(),
            connection,
        })
    }

    pub fn close(&self) -> Result<(), PlatformError> {
        let session = self
            .session
            .lock()
            .map_err(|_| {
                PlatformError::Unavailable("portal screencast session lock poisoned".into())
            })?
            .take();
        let Some(session) = session else {
            return Ok(());
        };
        zbus::block_on(async {
            let proxy = Proxy::new(&self.connection, PORTAL, session.as_str(), SESSION).await?;
            proxy.call::<_, _, ()>("Close", &()).await
        })
        .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
}

impl PortalCapture {
    pub fn connect() -> Result<Self, PlatformError> {
        let connection = zbus::block_on(Connection::session()).map_err(|error| {
            PlatformError::Unavailable(format!("portal session bus unavailable: {error}"))
        })?;
        let owned: bool = zbus::block_on(async {
            let bus = Proxy::new(
                &connection,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
            )
            .await?;
            bus.call("NameHasOwner", &(PORTAL,)).await
        })
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if !owned {
            return Err(PlatformError::Unavailable(
                "xdg-desktop-portal is not running".into(),
            ));
        }
        Ok(Self { connection })
    }

    fn screenshot(
        &self,
        interactive: bool,
        include_cursor: bool,
    ) -> Result<PathBuf, PlatformError> {
        let options = HashMap::from([
            ("interactive", OwnedVariant::from(interactive)),
            ("show-pointer", OwnedVariant::from(include_cursor)),
        ]);
        let results = super::portal_request::call(
            &self.connection,
            SCREENSHOT,
            "Screenshot",
            &("", options),
            "portal screenshot request",
        )?;
        let uri = results.get("uri").ok_or(PlatformError::Unavailable(
            "portal response has no screenshot URI".into(),
        ))?;
        let uri = uri.try_clone().map_err(|error| {
            PlatformError::Unavailable(format!("invalid portal screenshot URI: {error}"))
        })?;
        let uri = String::try_from(uri).map_err(|error| {
            PlatformError::Unavailable(format!("invalid portal screenshot URI: {error}"))
        })?;
        file_uri_to_path(&uri)
    }

    fn displays_from_session() -> Result<Vec<DisplayInfo>, PlatformError> {
        crate::capture::screens()
            .map(|screens| {
                screens
                    .into_iter()
                    .map(|screen| DisplayInfo {
                        id: screen.name.clone(),
                        name: screen.name.clone(),
                        bounds: super::core::Rect {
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

    fn crop_display(
        frame: CapturedFrame,
        display: &DisplayInfo,
        displays: &[DisplayInfo],
    ) -> Result<CapturedFrame, PlatformError> {
        if displays.len() == 1 {
            return Ok(frame);
        }
        let left = displays
            .iter()
            .map(|item| item.bounds.x)
            .fold(f64::INFINITY, f64::min);
        let top = displays
            .iter()
            .map(|item| item.bounds.y)
            .fold(f64::INFINITY, f64::min);
        let width = displays
            .iter()
            .map(|item| item.bounds.right() - left)
            .fold(0., f64::max);
        let height = displays
            .iter()
            .map(|item| item.bounds.bottom() - top)
            .fold(0., f64::max);
        if width <= 0. || height <= 0. {
            return Err(PlatformError::InvalidData("显示器布局无效"));
        }
        let scale_x = frame.pixels.width as f64 / width;
        let scale_y = frame.pixels.height as f64 / height;
        let x = ((display.bounds.x - left) * scale_x).round().max(0.) as u32;
        let y = ((display.bounds.y - top) * scale_y).round().max(0.) as u32;
        let right = ((display.bounds.right() - left) * scale_x)
            .round()
            .min(frame.pixels.width as f64) as u32;
        let bottom = ((display.bounds.bottom() - top) * scale_y)
            .round()
            .min(frame.pixels.height as f64) as u32;
        Ok(CapturedFrame {
            pixels: frame
                .pixels
                .crop(x, y, right.saturating_sub(x), bottom.saturating_sub(y))?,
            origin: Point {
                x: display.bounds.x,
                y: display.bounds.y,
            },
            scale: display.scale,
            source: "linux-portal/display".into(),
            damage: None,
        })
    }

    fn crop_area(
        frame: CapturedFrame,
        area: super::core::Rect,
        displays: &[DisplayInfo],
    ) -> Result<CapturedFrame, PlatformError> {
        if area.w <= 0. || area.h <= 0. {
            return Err(PlatformError::InvalidData("区域尺寸无效"));
        }
        let left = displays
            .iter()
            .map(|item| item.bounds.x)
            .fold(f64::INFINITY, f64::min);
        let top = displays
            .iter()
            .map(|item| item.bounds.y)
            .fold(f64::INFINITY, f64::min);
        let width = displays
            .iter()
            .map(|item| item.bounds.right() - left)
            .fold(0., f64::max);
        let height = displays
            .iter()
            .map(|item| item.bounds.bottom() - top)
            .fold(0., f64::max);
        if width <= 0. || height <= 0. {
            return Err(PlatformError::InvalidData("显示器布局无效"));
        }
        let scale_x = frame.pixels.width as f64 / width;
        let scale_y = frame.pixels.height as f64 / height;
        let x = ((area.x - left) * scale_x).round().max(0.) as u32;
        let y = ((area.y - top) * scale_y).round().max(0.) as u32;
        let right = ((area.right() - left) * scale_x)
            .round()
            .min(frame.pixels.width as f64) as u32;
        let bottom = ((area.bottom() - top) * scale_y)
            .round()
            .min(frame.pixels.height as f64) as u32;
        let pixels = frame
            .pixels
            .crop(x, y, right.saturating_sub(x), bottom.saturating_sub(y))?;
        Ok(CapturedFrame {
            pixels,
            origin: Point {
                x: area.x,
                y: area.y,
            },
            scale: scale_x,
            source: "linux-portal/area".into(),
            damage: None,
        })
    }
}

impl CaptureProvider for PortalCapture {
    fn id(&self) -> &'static str {
        "linux-portal"
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        Self::displays_from_session()
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let started = Instant::now();
        let target = request.target;
        let interactive = match &target {
            CaptureTarget::Desktop => false,
            CaptureTarget::Window(_) => true,
            CaptureTarget::Display(_) => false,
            // xdg-desktop-portal has no area argument. Capture the desktop
            // without an interactive chooser and crop it below so scroll
            // sampling never opens a second screenshot request.
            CaptureTarget::Area(_) => false,
        };
        let path = self.screenshot(interactive, request.include_cursor)?;
        let image = super::image::load_png(&path)?;
        crate::capture::profile_capture(
            "portal",
            format_args!(
                "target={} elapsed_ms={:.2} pixels={}x{} path={}",
                match &target {
                    CaptureTarget::Desktop => "desktop",
                    CaptureTarget::Window(_) => "window",
                    CaptureTarget::Display(_) => "display",
                    CaptureTarget::Area(_) => "area",
                },
                started.elapsed().as_secs_f64() * 1000.,
                image.width,
                image.height,
                path.display(),
            ),
        );
        let frame = CapturedFrame {
            pixels: image,
            origin: Point::default(),
            scale: 1.,
            source: "linux-portal/screenshot".into(),
            damage: None,
        };
        if let CaptureTarget::Display(id) = target {
            let displays = Self::displays_from_session()?;
            let display = displays
                .iter()
                .find(|display| display.id == id)
                .ok_or_else(|| PlatformError::Unavailable(format!("显示器不存在: {id}")))?;
            return Self::crop_display(frame, display, &displays);
        }
        if let CaptureTarget::Area(area) = target {
            return Self::crop_area(frame, area, &Self::displays_from_session()?);
        }
        Ok(frame)
    }
}

impl CaptureProvider for PortalPipeWireCapture {
    fn id(&self) -> &'static str {
        "linux-portal-pipewire"
    }

    fn displays(&self) -> Result<Vec<DisplayInfo>, PlatformError> {
        PortalCapture::displays_from_session()
    }

    fn capture(&self, request: CaptureRequest) -> Result<CapturedFrame, PlatformError> {
        let started = Instant::now();
        let target = match &request.target {
            CaptureTarget::Desktop => "desktop",
            CaptureTarget::Display(_) => "display",
            CaptureTarget::Area(_) => "area",
            CaptureTarget::Window(_) => "window",
        };
        let result = self.worker.capture(request);
        if let Ok(frame) = &result {
            crate::capture::profile_capture(
                "portal-pipewire",
                format_args!(
                    "target={target} elapsed_ms={:.2} pixels={}x{} source={}",
                    started.elapsed().as_secs_f64() * 1000.,
                    frame.pixels.width,
                    frame.pixels.height,
                    frame.source,
                ),
            );
        }
        result
    }
}

fn file_uri_to_path(uri: &str) -> Result<PathBuf, PlatformError> {
    let encoded = uri
        .strip_prefix("file://")
        .ok_or(PlatformError::InvalidData("portal URI is not a file URI"))?;
    let mut bytes = Vec::with_capacity(encoded.len());
    let raw = encoded.as_bytes();
    let mut index = 0;
    while index < raw.len() {
        if raw[index] == b'%' {
            if index + 2 >= raw.len() {
                return Err(PlatformError::InvalidData("truncated URI escape"));
            }
            let high = (raw[index + 1] as char).to_digit(16);
            let low = (raw[index + 2] as char).to_digit(16);
            let (Some(high), Some(low)) = (high, low) else {
                return Err(PlatformError::InvalidData("invalid URI escape"));
            };
            bytes.push((high * 16 + low) as u8);
            index += 3;
        } else {
            bytes.push(raw[index]);
            index += 1;
        }
    }
    let path = PathBuf::from(
        String::from_utf8(bytes)
            .map_err(|_| PlatformError::InvalidData("portal URI is not UTF-8"))?,
    );
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(PlatformError::InvalidData("portal URI is not absolute"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_pipewire_frame(
        position: (i32, i32),
        color: [u8; 4],
        scale_milli: u32,
    ) -> PipeWireFrame {
        PipeWireFrame {
            pixels: PixelBuffer::new(1, 1, color.to_vec()).unwrap(),
            format: super::super::pipewire::PipeWireVideoFormat::Rgba,
            source_stride: 4,
            modifier: 0,
            node_id: 1,
            position,
            logical_size: (1, 1),
            scale_milli,
            captured_at_ns: 0,
            source_type: Some(1),
            source_id: Some(1),
            mapping_id: Some("test".into()),
            restore_token: Some("restore".into()),
        }
    }
    #[test]
    fn decodes_file_uri() {
        assert_eq!(
            file_uri_to_path("file:///tmp/a%20b.png").unwrap(),
            PathBuf::from("/tmp/a b.png")
        );
    }
    #[test]
    fn rejects_non_file_uri() {
        assert!(file_uri_to_path("https://example.invalid/a").is_err());
    }

    #[test]
    fn composes_pipewire_frames_with_negative_origin() {
        let frame = compose_pipewire_frames(vec![
            test_pipewire_frame((-1, 0), [255, 0, 0, 255], 1000),
            test_pipewire_frame((0, 0), [0, 255, 0, 255], 1000),
        ])
        .unwrap();
        assert_eq!(frame.pixels.width, 2);
        assert_eq!(frame.pixels.height, 1);
        assert_eq!(frame.origin, Point { x: -1., y: 0. });
        assert_eq!(frame.pixels.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn pooled_desktop_clears_uncovered_gaps() {
        let mut pool = PixelBufferPool::new(1);
        let mut previous = pool.acquire(3, 1).unwrap();
        previous.rgba.fill(222);
        drop(previous);
        let frame = compose_pipewire_frames_with_pool(
            vec![
                test_pipewire_frame((-1, 0), [1; 4], 1000),
                test_pipewire_frame((1, 0), [2; 4], 1000),
            ],
            &mut pool,
        )
        .unwrap();
        assert_eq!(&frame.pixels.rgba[4..8], &[0; 4]);
    }

    #[test]
    fn mixed_dpi_rescale_uses_nearest_neighbor_without_float_pixel_mapping() {
        let frame = PipeWireFrame {
            pixels: PixelBuffer::new(
                2,
                2,
                vec![1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255, 4, 0, 0, 255],
            )
            .unwrap(),
            format: super::super::pipewire::PipeWireVideoFormat::Rgba,
            source_stride: 8,
            modifier: 0,
            node_id: 1,
            position: (0, 0),
            logical_size: (2, 2),
            scale_milli: 1000,
            captured_at_ns: 0,
            source_type: None,
            source_id: None,
            mapping_id: None,
            restore_token: None,
        };
        let mut pool = PixelBufferPool::new(1);
        let scaled = rescale_pipewire_pixels(&frame, 2., &mut pool).unwrap();
        assert_eq!((scaled.width, scaled.height), (4, 4));
        assert_eq!(scaled.rgba[0], 1);
        assert_eq!(scaled.rgba[4 * 3], 2);
        assert_eq!(scaled.rgba[(2 * 4) * 4], 3);
        assert_eq!(scaled.rgba[(3 * 4 + 3) * 4], 4);
    }

    #[test]
    fn crops_area_from_a_noninteractive_desktop_frame() {
        let frame = CapturedFrame {
            pixels: crate::platform::core::PixelBuffer::new(
                4,
                2,
                [
                    1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255, 13, 14, 15, 255, 16,
                    17, 18, 255, 19, 20, 21, 255, 22, 23, 24, 255,
                ]
                .to_vec(),
            )
            .unwrap(),
            origin: Point::default(),
            scale: 1.,
            source: "test".into(),
            damage: None,
        };
        let displays = vec![DisplayInfo {
            id: "display".into(),
            name: "display".into(),
            bounds: crate::platform::core::Rect {
                x: 0.,
                y: 0.,
                w: 4.,
                h: 2.,
            },
            scale: 1.,
        }];
        let cropped = PortalCapture::crop_area(
            frame,
            crate::platform::core::Rect {
                x: 1.,
                y: 0.,
                w: 2.,
                h: 2.,
            },
            &displays,
        )
        .unwrap();
        assert_eq!(cropped.pixels.width, 2);
        assert_eq!(cropped.pixels.height, 2);
        assert_eq!(
            cropped.pixels.rgba,
            [4, 5, 6, 255, 7, 8, 9, 255, 16, 17, 18, 255, 19, 20, 21, 255]
        );
        assert_eq!(cropped.source, "linux-portal/area");
    }

    #[test]
    fn rejects_duplicate_pipewire_node_matches() {
        let descriptor = PortalStreamDescriptor {
            node_id: 7,
            ..PortalStreamDescriptor::default()
        };
        let nodes = vec![
            PipeWireNode {
                id: 7,
                ..PipeWireNode::default()
            },
            PipeWireNode {
                id: 8,
                node_id: Some(7),
                ..PipeWireNode::default()
            },
        ];
        assert_eq!(
            select_stream_node(&nodes, &descriptor),
            Err(PlatformError::InvalidData(
                "PipeWire ScreenCast node id matched multiple registry entries"
            ))
        );
    }

    #[test]
    fn decodes_portal_session_handle_as_object_path() {
        let results = HashMap::from([(
            "session_handle".to_owned(),
            OwnedVariant::try_from(zbus::Variant::from(
                OwnedObjectPath::try_from("/org/freedesktop/portal/session/mock").unwrap(),
            ))
            .unwrap(),
        )]);
        assert_eq!(
            PortalScreenCast::session_path(&results).unwrap().as_str(),
            "/org/freedesktop/portal/session/mock"
        );
    }

    #[test]
    fn decodes_legacy_portal_session_handle_string() {
        let results = HashMap::from([(
            "session_handle".to_owned(),
            OwnedVariant::from(Str::from("/org/freedesktop/portal/session/legacy")),
        )]);
        assert_eq!(
            PortalScreenCast::session_path(&results).unwrap().as_str(),
            "/org/freedesktop/portal/session/legacy"
        );
    }
}
