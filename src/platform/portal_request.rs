//! Race-free xdg-desktop-portal request handling.
//!
//! Portal methods return a request object path and deliver the result through
//! a `Response` signal. The signal can be emitted immediately after the method
//! call returns, so every Linux portal adapter must subscribe before invoking
//! the method. Keeping that sequencing in one helper prevents Screenshot,
//! ScreenCast and GlobalShortcuts from each reintroducing the same race.

use super::core::PlatformError;
use futures_util::{StreamExt, pin_mut};
use serde::Serialize;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::time::Duration;
use zbus::message::Type;
use zbus::{
    Connection, DynamicType, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Proxy,
};

const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";

/// Call a portal method that completes through a `Request.Response` signal.
///
/// The match stream is installed before the method call. Responses belonging
/// to other concurrent requests are ignored by matching the returned object
/// path. A bounded timeout turns a lost portal service into a diagnostic error
/// instead of an indefinite wait.
pub fn call<B>(
    connection: &Connection,
    interface: &str,
    method: &str,
    body: &B,
    error_context: &str,
) -> Result<HashMap<String, OwnedVariant>, PlatformError>
where
    B: Serialize + DynamicType,
{
    let (code, results): (u32, HashMap<String, OwnedVariant>) = zbus::block_on(async {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(REQUEST_INTERFACE)
            .member("Response")
            .build()?;
        let mut responses = MessageStream::for_match_rule(
            rule,
            connection,
            Some(NonZeroUsize::new(16).expect("non-zero match queue")),
        )
        .await?;
        let proxy = Proxy::new(
            connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            interface,
        )
        .await?;
        let request: OwnedObjectPath = proxy.call(method, body).await?;
        let request_path = request.as_str().to_owned();
        let timeout = async_io::Timer::after(Duration::from_secs(10));
        pin_mut!(timeout);
        loop {
            let response = responses.next();
            pin_mut!(response);
            let message = match futures_util::future::select(response, timeout.as_mut()).await {
                futures_util::future::Either::Left((message, _)) => message
                    .ok_or_else(|| zbus::Error::Failure("portal response stream ended".into()))??,
                futures_util::future::Either::Right((_, _)) => {
                    return Err(zbus::Error::Failure(format!(
                        "{error_context} Response timed out for request {request_path}"
                    )));
                }
            };
            if message.header().path().map(|path| path.as_str()) != Some(request_path.as_str()) {
                continue;
            }
            break message.body().deserialize();
        }
    })
    .map_err(|error| PlatformError::Unavailable(format!("{error_context}: {error}")))?;

    if code != 0 {
        return Err(if code == 1 {
            PlatformError::UserCancelled
        } else {
            PlatformError::Unavailable(format!("{error_context} response code {code}"))
        });
    }
    Ok(results)
}
