use crate::capture::Screen;
use crate::editor::Action;
use crate::graphics::{Image, pt};
use crate::window::{Event, Window};
use crate::{capture, output, platform, preferences, scroll, settings, shortcuts, window};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env,
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

fn lock(name: &str) -> Result<File> {
    let dir = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").context("未找到桌面运行目录")?);
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(format!("nuxshot-{name}.lock")))?;
    file.try_lock().context("NuxShot 已在运行")?;
    Ok(file)
}

fn capture_editor_frames(screens: &[Screen]) -> Result<Vec<Image>> {
    let started = std::time::Instant::now();
    let service = platform::host::CaptureService::linux();
    let displays = service
        .displays()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    ensure!(
        displays.len() == screens.len(),
        "显示器列表在捕获和遮罩之间发生变化"
    );
    let frames = service
        .capture_displays(
            &displays,
            preferences::current().cursor,
            preferences::current().decoration,
        )?
        .into_iter()
        .map(|frame| {
            Image::from_rgba(
                frame.pixels.width as i32,
                frame.pixels.height as i32,
                &frame.pixels.rgba,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    capture::profile_capture(
        "editor",
        format_args!(
            "backend={} displays={} total_ms={:.2}",
            service.selection.id,
            frames.len(),
            started.elapsed().as_secs_f64() * 1000.,
        ),
    );
    Ok(frames)
}

fn capture_ui(screens: &[Screen], initial: Option<Image>) -> Result<()> {
    let _lock = lock("capture")?;
    let loaded = initial.is_some();
    let images = match initial {
        Some(image) => vec![image],
        None => capture_editor_frames(screens)?,
    };
    let windows: Vec<_> = screens
        .iter()
        .zip(images)
        .map(|(s, image)| {
            Window::new(
                s,
                image,
                if loaded {
                    window::Role::Edit
                } else {
                    window::Role::Capture
                },
            )
        })
        .collect();
    let mut current = 0;
    for win in &windows {
        if loaded {
            let mut e = win.edit();
            e.selection = Some(e.bounds)
        }
        win.present();
    }
    // Flush the initial present before entering the blocking event loop. GTK
    // otherwise waits for its first event, which makes the dimmed capture
    // surface appear one frame later on some compositors.
    while window::step(false) {}
    windows[0].activate(true);
    window::step(false);
    loop {
        window::step(true);
        for (id, source) in windows.iter().enumerate() {
            while let Some(event) = source.next() {
                if id != current
                    && matches!(
                        event,
                        Event::Press(..) | Event::Motion(_) | Event::Activate(_)
                    )
                {
                    let old = &windows[current];
                    if !old.edit().idle() {
                        continue;
                    }
                    old.finish_text(true);
                    old.activate(false);
                    current = id;
                    source.activate(true);
                }
                let win = &windows[current];
                if win.typing() {
                    match event {
                        Event::Activate(action) => win.finish_text(action != Action::Cancel),
                        Event::Text | Event::Press(..) => {
                            win.finish_text(true);
                            continue;
                        }
                        Event::Key(0xff1b, ..) | Event::Right => {
                            win.finish_text(false);
                            continue;
                        }
                        Event::Close => return Ok(()),
                        _ => continue,
                    }
                }
                let mut e = win.edit();
                let action = match event {
                    Event::Activate(action) => Some(action),
                    Event::Key(key, ctrl, shift) => e.key(key, ctrl, shift),
                    Event::Motion(p) => {
                        e.motion(p);
                        None
                    }
                    Event::Press(p, double) => e.press(p, double),
                    Event::Release(p) => {
                        if current == id {
                            e.release(p)
                        }
                        None
                    }
                    Event::Wheel(dy, _) => Some(Action::Size(-dy.signum() as i32)),
                    Event::Right if e.selection.is_some() => {
                        e.reset();
                        None
                    }
                    Event::Close | Event::Right => return Ok(()),
                    Event::Text => None,
                };
                win.redraw();
                let Some(a) = action.and_then(|a| e.act(a)) else {
                    continue;
                };
                if a == Action::Cancel {
                    return Ok(());
                }
                if let Action::Type(p) = a {
                    drop(e);
                    win.start_text(p);
                    continue;
                }
                let r = e.selection.unwrap_or(e.bounds);
                let scale = 1. / e.sx;
                let color = e.color();
                let image = if matches!(a, Action::Scroll | Action::Color) {
                    None
                } else {
                    Some(e.export()?)
                };
                drop(e);
                for w in &windows {
                    w.hide()
                }
                while window::step(false) {}
                let result = (|| -> Result<()> {
                    if a == Action::Color {
                        return output::text(&color);
                    }
                    if a == Action::Scroll {
                        ensure!(!loaded, "文件编辑模式无法滚动截屏");
                        std::thread::sleep(Duration::from_millis(250));
                        if let Some(long) = scroll::run(&screens[current], r)? {
                            output::copy(&long)?;
                            output::success(&format!("已复制长截图  {} × {}", long.w, long.h));
                        }
                        return Ok(());
                    }
                    let image = image.context("导出截图失败")?;
                    match a {
                        Action::Copy => output::copy(&image)?,
                        Action::Save => {
                            output::save(&image)?;
                        }
                        Action::Pin => output::pin(&image, r.x as i32, r.y as i32, current, scale)?,
                        Action::Ocr | Action::Qr => {
                            let text = if a == Action::Qr {
                                output::qr(&image)?
                            } else {
                                output::ocr(&image)?
                            };
                            if a == Action::Ocr {
                                if let Some(edited) = output::edit_text(&text)? {
                                    output::text(&edited)?;
                                    output::success(&format!(
                                        "已复制 {} 个字符",
                                        edited.chars().count()
                                    ));
                                }
                            } else {
                                output::text(&text)?;
                                output::success(&format!("已复制 {} 个字符", text.chars().count()));
                            }
                        }
                        _ => bail!("未知操作"),
                    }
                    Ok(())
                })();
                if let Err(err) = result {
                    eprintln!("{err:#}");
                    output::notify(&format!("{err:#}"));
                    for w in &windows {
                        w.present()
                    }
                } else {
                    return Ok(());
                }
            }
        }
    }
}

fn contract_frame_image(frame: platform::core::CapturedFrame) -> Result<Image> {
    Image::from_rgba(
        frame.pixels.width as i32,
        frame.pixels.height as i32,
        &frame.pixels.rgba,
    )
}

fn contract_fullscreen() -> Result<Image> {
    let runtime = platform::host::CaptureService::linux();
    let frame = runtime
        .execute(platform::host::CaptureAction::Desktop)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    contract_frame_image(frame)
}

fn diagnose() -> Result<()> {
    let capture = platform::host::CaptureService::linux();
    let services = platform::host::PlatformServices::linux()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let mut status = platform::current_status(false)
        .as_object()
        .cloned()
        .context("平台诊断状态无效")?;
    status.insert(
        "capture_backend".into(),
        serde_json::Value::String(capture.selection.id.into()),
    );
    status.insert(
        "capture_backend_reason".into(),
        serde_json::Value::String(capture.selection.reason.into()),
    );
    status.insert(
        "backend_caps".into(),
        serde_json::Value::Number(capture.selection.caps.bits().into()),
    );
    status.insert(
        "capture_backend_trace".into(),
        serde_json::to_value(capture.selection_trace())?,
    );
    status.insert(
        "capture_fallback".into(),
        serde_json::json!({
            "chain": capture.selection_trace().fallback_chain,
            "policy": "unsupported target continues through the constructed provider chain"
        }),
    );
    status.insert(
        "shortcut_backend".into(),
        serde_json::Value::String(services.shortcuts.id().into()),
    );
    status.insert(
        "shortcut_detected_backend".into(),
        serde_json::Value::String(services.shortcuts.detected_backend().into()),
    );
    status.insert(
        "shortcut_registration".into(),
        serde_json::Value::String("not-attempted-by-diagnose".into()),
    );
    status.insert(
        "shortcut_health".into(),
        serde_json::json!({
            "state": "NotStarted",
            "detail": "diagnose 只探测后端，不注册快捷键，也不启动 listener"
        }),
    );
    let notification_backend = status
        .get("notifications")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::String("通知后端未探测".into()));
    status.insert("notification_backend".into(), notification_backend);
    status.insert(
        "pipewire_runtime".into(),
        platform::pipewire::probe_status(),
    );
    status.insert(
        "tray_backend".into(),
        serde_json::Value::String(services.tray.id().into()),
    );
    status.insert(
        "capabilities".into(),
        serde_json::json!([
            "screen-capture",
            "window-capture",
            "clipboard",
            "global-shortcuts",
            "notifications",
            "tray",
            "filesystem"
        ]),
    );
    println!("{}", serde_json::to_string_pretty(&status)?);
    Ok(())
}

fn shortcut_snippet(compositor: &str) -> Result<()> {
    let settings = shortcuts::Settings::load()?;
    let bindings = shortcuts::bindings(&settings)?;
    let snippet = platform::linux_shortcuts::config_snippet(compositor, &bindings)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    print!("{snippet}");
    Ok(())
}

fn screencast_probe() -> Result<()> {
    let connection =
        zbus::block_on(zbus::Connection::session()).context("无法连接 session D-Bus")?;
    let portal = platform::linux_portal::PortalScreenCast::connect(connection)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let isolated_mock = std::env::var_os("NUXSHOT_MOCK_LOG").is_some();
    let (stream_count, pipewire_state, connection_kind, node_count, frame_count, health) =
        if isolated_mock {
            // The private D-Bus mock returns a descriptor solely to verify Unix FD
            // transfer. It is not a PipeWire server, so attaching a core here
            // would wait for a handshake that the mock intentionally cannot send.
            let negotiation = portal.negotiate().map_err(|error| {
                anyhow::anyhow!("Portal ScreenCast negotiation failed: {error}")
            })?;
            let fd = portal
                .open_pipewire_remote_fd(&negotiation)
                .map_err(|error| anyhow::anyhow!("Portal OpenPipeWireRemote failed: {error}"))?;
            drop(fd);
            portal
                .close()
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            (
                negotiation.streams.len(),
                "remote-fd-received",
                "portal-mock".to_owned(),
                0usize,
                0usize,
                "mock remote does not provide a PipeWire graph".to_owned(),
            )
        } else {
            let mut session = platform::linux_portal::PortalPipeWireSession::new(portal);
            let frames = session
                .capture_frames(std::time::Duration::from_secs(3))
                .map_err(|error| {
                    anyhow::anyhow!("Portal/PipeWire frame capture failed: {error}")
                })?;
            let connection_kind = "portal-remote".to_owned();
            let node_count = frames
                .iter()
                .map(|frame| frame.node_id)
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            let frame_count = frames.len();
            let health = session.health().detail.clone();
            session
                .close()
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            (
                frame_count,
                "remote-frame-captured",
                connection_kind,
                node_count,
                frame_count,
                health,
            )
        };
    println!(
        "{}",
        serde_json::json!({
            "portal": "screencast-control-ready",
            "pipewire": pipewire_state,
            "connection_kind": connection_kind,
            "stream_metadata_count": stream_count,
            "node_count": node_count,
            "frames": frame_count,
            "health": health
        })
    );
    Ok(())
}

fn screencast_benchmark(
    frames_argument: Option<PathBuf>,
    timeout_argument: Option<std::ffi::OsString>,
) -> Result<()> {
    if std::env::var_os("NUXSHOT_MOCK_LOG").is_some() {
        bail!(
            "PipeWire performance benchmark requires a real Portal remote, not the desktop-bus mock"
        );
    }
    let frames = frames_argument
        .as_deref()
        .and_then(|value| value.to_str())
        .map(str::parse::<usize>)
        .transpose()?
        .unwrap_or(60)
        .clamp(1, 10_000);
    let timeout_ms = timeout_argument
        .as_deref()
        .and_then(|value| value.to_str())
        .map(str::parse::<u64>)
        .transpose()?
        .unwrap_or(2_000)
        .clamp(1, 60_000);
    let connection =
        zbus::block_on(zbus::Connection::session()).context("无法连接 session D-Bus")?;
    eprintln!("NuxShot benchmark stage=connect-portal");
    let portal = platform::linux_portal::PortalScreenCast::connect(connection)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let mut session = platform::linux_portal::PortalPipeWireSession::new(portal);
    let mut samples = Vec::with_capacity(frames);
    let mut stream_counts = Vec::with_capacity(frames);
    let started = std::time::Instant::now();
    for index in 0..frames {
        eprintln!(
            "NuxShot benchmark stage=capture sample={}/{} timeout_ms={}",
            index + 1,
            frames,
            timeout_ms
        );
        let sample_started = std::time::Instant::now();
        let captured = session
            .capture_frames(Duration::from_millis(timeout_ms))
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        stream_counts.push(captured.len());
        samples.push(sample_started.elapsed().as_secs_f64() * 1000.);
    }
    eprintln!("NuxShot benchmark stage=close");
    session
        .close()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let percentile = |fraction: f64| {
        let index = ((sorted.len().saturating_sub(1)) as f64 * fraction).round() as usize;
        sorted[index]
    };
    let average_ms = samples.iter().sum::<f64>() / samples.len() as f64;
    let peak_rss_kib = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmHWM:")
                    .and_then(|value| value.split_whitespace().next())
                    .and_then(|value| value.parse::<u64>().ok())
            })
        });
    let cpu_count = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1);
    let load_average_1m = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|value| value.split_whitespace().next()?.parse::<f64>().ok());
    let load_per_cpu = load_average_1m.map(|value| value / cpu_count as f64);
    let contention_warning = load_per_cpu.is_some_and(|value| value > 1.0);
    println!(
        "{}",
        serde_json::json!({
            "provider": "portal-pipewire",
            "frames_requested": frames,
            "samples": samples.len(),
            "stream_counts": stream_counts,
            "timeout_ms": timeout_ms,
            "total_ms": started.elapsed().as_secs_f64() * 1000.,
            "average_ms": average_ms,
            "p50_ms": percentile(0.50),
            "p95_ms": percentile(0.95),
            "peak_rss_kib": peak_rss_kib,
            "cpu_count": cpu_count,
            "load_average_1m": load_average_1m,
            "load_per_cpu": load_per_cpu,
            "contention_warning": contention_warning,
            "health": session.health(),
        })
    );
    Ok(())
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let command = args.next().unwrap_or_else(|| "open".into());
    let cmd = command.to_str().context("命令格式无效")?;
    let path = args.next().map(PathBuf::from);
    match cmd {
        "-h" | "--help" => {
            println!(
                "NuxShot · 截图与贴图
  open / settings  打开 NSH 控制中心并驻留托盘
  capture          框选、标注、取色
  delay            按设置延迟截图
  full [PNG]       复制整个桌面或保存到文件
  window           复制活动窗口
  pin [PNG]        贴出剪贴板或文件
  edit PNG         标注图片
  ocr PNG / qr PNG 识别文字或条码
  pictures         打开截图目录
  diagnose         输出当前平台后端与能力诊断
  screencast-probe 在隔离 session 中验证 Portal ScreenCast + PipeWire remote FD
  screencast-benchmark [帧数] [超时毫秒]
                   在同一 Portal/PipeWire session 中连续采样并输出 P50/P95、RSS 和计数
  shortcut-snippet niri|hyprland
                   输出可复制的 compositor 快捷键配置片段
  tray             仅启动托盘和全局快捷键服务"
            );
            return Ok(());
        }
        "--version" | "-V" => {
            let renderer = "NSH 0.11.1";
            println!("NuxShot {} ({renderer})", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "ocr" | "qr" => {
            let image = Image::load(&path.context("需要 PNG 路径")?)?;
            println!(
                "{}",
                if cmd == "ocr" {
                    output::ocr(&image)?
                } else {
                    output::qr(&image)?
                }
            );
            return Ok(());
        }
        "pictures" => return output::open(&output::directory()?),
        "diagnose" => return diagnose(),
        "screencast-probe" => return screencast_probe(),
        "screencast-benchmark" => {
            return screencast_benchmark(path, args.next());
        }
        "shortcut-snippet" => {
            let compositor = path
                .as_deref()
                .and_then(|value| value.to_str())
                .context("需要 niri 或 hyprland")?;
            return shortcut_snippet(compositor);
        }
        "tray" | "open" | "settings" | "gui" => return settings::run(cmd == "tray"),
        _ => (),
    }
    if cmd == "delay" {
        std::thread::sleep(Duration::from_secs(preferences::current().delay))
    }
    window::init()?;
    // Full-screen capture resolves through the platform contract. The screen
    // list below is only the GTK overlay geometry, not a capture backend.
    let screens = if cmd == "full" {
        Vec::new()
    } else {
        capture::screens()?
    };
    match cmd {
        "capture" | "delay" => capture_ui(&screens, None),
        "edit" => capture_ui(
            &screens,
            Some(Image::load(&path.context("需要 PNG 路径")?)?),
        ),
        "full" => {
            let image = contract_fullscreen()?;
            if let Some(dest) = path {
                image.save(&dest)
            } else {
                output::copy(&image)
            }
        }
        "window" => {
            let runtime = platform::host::CaptureService::linux();
            let frame = runtime
                .execute(platform::host::CaptureAction::Window("active".into()))
                .map_err(|error| anyhow::anyhow!(error.to_string()))?;
            output::copy(&contract_frame_image(frame)?)
        }
        "pin" | "pin-stdin" => {
            let (image, id, pos, scale) = if cmd == "pin-stdin" {
                let x = path
                    .and_then(|p| p.to_str()?.parse().ok())
                    .context("缺少贴图位置")?;
                let mut number = || -> Result<f64> {
                    Ok(args
                        .next()
                        .context("缺少贴图参数")?
                        .to_str()
                        .context("参数错误")?
                        .parse()?)
                };
                let y = number()?;
                let id = number()? as usize;
                let scale = number()?;
                (output::stdin_image()?, id, pt(x, y), scale)
            } else {
                let img = if let Some(path) = path {
                    Image::load(Path::new(&path))?
                } else {
                    output::paste()?
                };
                (img, 0, pt(80., 80.), 1.)
            };
            let screen = screens.get(id).unwrap_or(&screens[0]);
            Window::new(screen, image, window::Role::Pin).pin(screen, id, pos, scale)
        }
        _ => bail!("未知命令，请使用 nuxshot --help"),
    }
}
pub fn start() {
    if let Err(e) = run() {
        eprintln!("NuxShot: {e:#}");
        if should_notify_cli_error(env::args_os().nth(1).as_deref().and_then(|s| s.to_str())) {
            output::notify(&format!("{e:#}"));
        }
        std::process::exit(1)
    }
}

fn should_notify_cli_error(command: Option<&str>) -> bool {
    !matches!(
        command,
        Some(
            "ocr"
                | "qr"
                | "diagnose"
                | "screencast-probe"
                | "screencast-benchmark"
                | "shortcut-snippet"
        )
    )
}

#[cfg(test)]
mod cli_error_tests {
    use super::should_notify_cli_error;

    #[test]
    fn diagnostics_fail_without_starting_desktop_feedback() {
        for command in [
            "ocr",
            "qr",
            "diagnose",
            "screencast-probe",
            "screencast-benchmark",
            "shortcut-snippet",
        ] {
            assert!(!should_notify_cli_error(Some(command)));
        }
        assert!(should_notify_cli_error(Some("capture")));
        assert!(should_notify_cli_error(None));
    }
}
