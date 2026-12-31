//! Platform-neutral lifecycle supervision for shortcut listeners.

use super::core::ShortcutHealth;
use std::{
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
    time::Duration,
};

/// Own the cancellation mechanism for as long as the worker can dispatch.
pub struct ShortcutListener {
    worker: Option<JoinHandle<Result<(), String>>>,
    cancel: Option<Box<dyn FnOnce() + Send>>,
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl ShortcutListener {
    pub fn new(
        worker: JoinHandle<Result<(), String>>,
        cancel: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            worker: Some(worker),
            cancel: Some(Box::new(cancel)),
            release: None,
        }
    }

    pub fn on_release(&mut self, release: impl FnOnce() + Send + 'static) {
        self.release = Some(Box::new(release));
    }

    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn join(&mut self) -> Result<(), String> {
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "快捷键监听线程异常退出".to_string())??;
        }
        Ok(())
    }
}

impl Drop for ShortcutListener {
    fn drop(&mut self) {
        if !self.finished()
            && let Some(stop) = self.cancel.take()
        {
            stop();
        }
        if let Err(error) = self.join() {
            eprintln!("NuxShot: {error}");
        }
        if let Some(release) = self.release.take() {
            release();
        }
    }
}

pub struct ShortcutSupervisor {
    stop: mpsc::Sender<()>,
    health: Arc<Mutex<ShortcutHealth>>,
    watcher: Option<JoinHandle<()>>,
}

impl ShortcutSupervisor {
    #[allow(dead_code)]
    pub fn start(
        listener: ShortcutListener,
        backend: impl Into<String>,
        report: impl FnMut(ShortcutHealth) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_reconnect(
            listener,
            backend,
            |_retry| Err("自动重连未配置".to_owned()),
            report,
        )
    }

    pub fn start_with_reconnect(
        listener: ShortcutListener,
        backend: impl Into<String>,
        mut reconnect: impl FnMut(u32) -> Result<(ShortcutListener, String), String> + Send + 'static,
        mut report: impl FnMut(ShortcutHealth) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (stop, receiver) = mpsc::channel();
        let health = Arc::new(Mutex::new(ShortcutHealth::registered(backend)));
        let state = Arc::clone(&health);
        let watcher = std::thread::Builder::new()
            .name("nuxshot-shortcut-supervisor".into())
            .spawn(move || {
                let mut listener = listener;
                let cancelled = |timeout| {
                    !matches!(
                        receiver.recv_timeout(timeout),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    )
                };
                loop {
                    while !listener.finished() {
                        if cancelled(Duration::from_millis(100)) {
                            return;
                        }
                    }
                    let detail = listener
                        .join()
                        .err()
                        .unwrap_or_else(|| "快捷键监听连接已断开".to_owned());
                    drop(listener);
                    let mut retry_count = 0;
                    let mut reconnected = None;
                    let mut last_error = String::new();
                    for _ in 0..3 {
                        retry_count += 1;
                        let backend = state
                            .lock()
                            .map(|current| current.backend.clone())
                            .unwrap_or_else(|_| "unknown".into());
                        let degraded_detail = if retry_count == 1 {
                            detail.clone()
                        } else {
                            format!("{detail}（第 {retry_count} 次）")
                        };
                        let degraded =
                            ShortcutHealth::degraded(backend, degraded_detail, retry_count);
                        if let Ok(mut current) = state.lock() {
                            *current = degraded.clone();
                        }
                        report(degraded);
                        if cancelled(Duration::from_millis(
                            200_u64.saturating_mul(1_u64 << retry_count.min(5)),
                        )) {
                            return;
                        }
                        match reconnect(retry_count) {
                            Ok(next) => {
                                reconnected = Some(next);
                                break;
                            }
                            Err(error) => last_error = error,
                        }
                    }
                    if let Some((next_listener, next_backend)) = reconnected {
                        let registered = ShortcutHealth {
                            backend: next_backend,
                            state: super::core::ShortcutState::Registered,
                            detail: "快捷键已重新注册，监听器正在运行".to_owned(),
                            retry_count,
                        };
                        if let Ok(mut current) = state.lock() {
                            *current = registered.clone();
                        }
                        report(registered);
                        listener = next_listener;
                        continue;
                    }
                    let backend = state
                        .lock()
                        .map(|current| current.backend.clone())
                        .unwrap_or_else(|_| "unknown".into());
                    let disconnected = ShortcutHealth {
                        backend,
                        state: super::core::ShortcutState::Disconnected,
                        detail: format!(
                            "快捷键自动重连失败（尝试 {retry_count} 次）：{last_error}"
                        ),
                        retry_count,
                    };
                    if let Ok(mut current) = state.lock() {
                        *current = disconnected.clone();
                    }
                    report(disconnected);
                    break;
                }
            })?;
        Ok(Self {
            health,
            watcher: Some(watcher),
            stop,
        })
    }

    pub fn health(&self) -> ShortcutHealth {
        self.health
            .lock()
            .map(|value| value.clone())
            .unwrap_or_else(|_| ShortcutHealth::disconnected("unknown", "快捷键健康状态锁已损坏"))
    }
}

impl Drop for ShortcutSupervisor {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(watcher) = self.watcher.take()
            && watcher.join().is_err()
        {
            eprintln!("NuxShot: 快捷键监督线程异常退出");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn listener_exit_becomes_disconnected_health() {
        let (sender, receiver) = mpsc::channel();
        let listener = ShortcutListener::new(std::thread::spawn(|| Ok(())), || {});
        let supervisor = ShortcutSupervisor::start(listener, "test", move |health| {
            sender.send(health).unwrap();
        })
        .unwrap();
        let degraded = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(degraded.backend, "test");
        assert_eq!(degraded.state, super::super::core::ShortcutState::Degraded);
        let mut health = degraded;
        for _ in 0..3 {
            health = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            if health.state == super::super::core::ShortcutState::Disconnected {
                break;
            }
        }
        assert_eq!(
            health.state,
            super::super::core::ShortcutState::Disconnected
        );
        assert_eq!(supervisor.health(), health);
    }

    #[test]
    fn reconnect_failure_reports_degraded_then_disconnected() {
        let (sender, receiver) = mpsc::channel();
        let listener = ShortcutListener::new(std::thread::spawn(|| Ok(())), || {});
        let supervisor = ShortcutSupervisor::start_with_reconnect(
            listener,
            "test",
            |_retry| Err("test reconnect failure".to_owned()),
            move |health| {
                sender.send(health).unwrap();
            },
        )
        .unwrap();
        let degraded = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(degraded.state, super::super::core::ShortcutState::Degraded);
        let mut disconnected = degraded;
        for _ in 0..3 {
            disconnected = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            if disconnected.state == super::super::core::ShortcutState::Disconnected {
                break;
            }
        }
        assert_eq!(
            disconnected.state,
            super::super::core::ShortcutState::Disconnected
        );
        assert_eq!(supervisor.health(), disconnected);
    }

    #[test]
    fn intentional_stop_joins_listener_without_reconnect() {
        let (send, receive) = mpsc::channel();
        let (finished, observed) = mpsc::channel();
        let listener = ShortcutListener::new(
            std::thread::spawn(move || {
                receive.recv().unwrap();
                finished.send(()).unwrap();
                Ok(())
            }),
            move || {
                send.send(()).unwrap();
            },
        );
        let (events, reports) = mpsc::channel();
        let supervisor = ShortcutSupervisor::start(listener, "test", move |event| {
            events.send(event).unwrap();
        })
        .unwrap();
        assert!(observed.try_recv().is_err());
        drop(supervisor);
        observed.try_recv().unwrap();
        assert!(reports.try_recv().is_err());
    }
}
