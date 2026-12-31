//! A compositor may send any number of sync replies before the next refresh.
//! Wait for a frame event on the dedicated display, bounded by elapsed time.
use super::core::PlatformError;
use futures_util::future::{Either, select};
use std::time::{Duration, Instant};
use wayland_client::{EventQueue, backend::WaylandError};

pub fn wait<S: 'static>(
    queue: &mut EventQueue<S>,
    state: &mut S,
    completed: impl Fn(&S) -> bool,
) -> Result<(), PlatformError> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let fail = |e: &dyn std::fmt::Display| {
        PlatformError::Unavailable(format!("Wayland frame dispatch: {e}"))
    };
    loop {
        queue.dispatch_pending(state).map_err(|e| fail(&e))?;
        if completed(state) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(fail(&"timeout waiting for ready or failed"));
        }
        queue.flush().map_err(|e| fail(&e))?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let fd = guard
            .connection_fd()
            .try_clone_to_owned()
            .map_err(|e| fail(&e))?;
        let io = async_io::Async::new(fd).map_err(|e| fail(&e))?;
        let result = async_io::block_on(select(
            Box::pin(io.readable()),
            async_io::Timer::at(deadline),
        ));
        match result {
            Either::Right(_) => return Err(fail(&"timeout waiting for ready or failed")),
            Either::Left((ready, _)) => ready.map_err(|e| fail(&e))?,
        }
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(fail(&e)),
        }
    }
}
