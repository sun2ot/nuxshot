//! KDE global shortcut adapter.

use super::{
    core::{PlatformError, ShortcutBinding},
    sdk::ShortcutProvider,
};
use crate::shortcuts::ShortcutAction;
use std::{collections::HashMap, sync::Mutex};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, Proxy},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Str},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const OBJECT: &str = "/org/freedesktop/portal/desktop";
const GLOBAL_SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";

pub struct KdeGlobalShortcuts {
    connection: Connection,
}

pub struct PortalGlobalShortcuts {
    connection: Connection,
    session: Mutex<Option<OwnedObjectPath>>,
}

impl PortalGlobalShortcuts {
    pub fn connect(connection: Connection) -> Result<Self, PlatformError> {
        let proxy = Proxy::new(
            &connection,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        )
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let owned: bool = proxy
            .call("NameHasOwner", &(PORTAL,))
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        if !owned {
            return Err(PlatformError::Unavailable(
                "xdg-desktop-portal is not running".into(),
            ));
        }
        Ok(Self {
            connection,
            session: Mutex::new(None),
        })
    }

    fn response(
        &self,
        path: &OwnedObjectPath,
    ) -> Result<HashMap<String, OwnedValue>, PlatformError> {
        let proxy = Proxy::new(&self.connection, PORTAL, path.as_str(), REQUEST)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let mut responses = proxy
            .receive_signal("Response")
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let message = responses.next().ok_or(PlatformError::Unavailable(
            "portal global shortcut response stream ended".into(),
        ))?;
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            message.body().deserialize().map_err(|error| {
                PlatformError::Unavailable(format!("invalid portal shortcut response: {error}"))
            })?;
        if code != 0 {
            return Err(if code == 1 {
                PlatformError::UserCancelled
            } else {
                PlatformError::Unavailable(format!("portal shortcut response code {code}"))
            });
        }
        Ok(results)
    }

    fn session_path(
        results: &HashMap<String, OwnedValue>,
    ) -> Result<OwnedObjectPath, PlatformError> {
        let value = results
            .get("session_handle")
            .ok_or(PlatformError::Unavailable(
                "portal response has no shortcut session".into(),
            ))?
            .try_clone()
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let path = String::try_from(value)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        OwnedObjectPath::try_from(path)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }

    fn close_path(&self, path: &OwnedObjectPath) -> Result<(), PlatformError> {
        let proxy = Proxy::new(&self.connection, PORTAL, path.as_str(), SESSION)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        proxy
            .call::<_, _, ()>("Close", &())
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }

    fn trigger(value: &str) -> String {
        value
            .split('+')
            .map(|part| part.to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join("+")
    }

    pub fn start_listener(
        &self,
        mut on_action: impl FnMut(ShortcutAction) + Send + 'static,
    ) -> Result<std::thread::JoinHandle<()>, PlatformError> {
        let session = self
            .session
            .lock()
            .map_err(|_| PlatformError::Unavailable("快捷键会话锁已损坏".into()))?
            .clone()
            .ok_or(PlatformError::Unavailable("快捷键会话尚未建立".into()))?;
        let rule = MatchRule::builder().msg_type(Type::Signal);
        let rule = rule
            .sender(PORTAL)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let rule = rule
            .interface(GLOBAL_SHORTCUTS)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let rule = rule
            .member("Activated")
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?
            .build();
        let messages = MessageIterator::for_match_rule(rule, &self.connection, Some(64))
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        std::thread::Builder::new()
            .name("nuxshot-portal-shortcuts".into())
            .spawn(move || {
                let _connection = session;
                for message in messages.flatten() {
                    let body = message.body();
                    let Ok((active, action, _timestamp, _options)) = body.deserialize::<(
                        OwnedObjectPath,
                        &str,
                        u64,
                        HashMap<String, OwnedValue>,
                    )>() else {
                        continue;
                    };
                    if active == _connection
                        && let Some(action) = ShortcutAction::from_id(action)
                    {
                        on_action(action);
                    }
                }
            })
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
}

impl ShortcutProvider for PortalGlobalShortcuts {
    fn id(&self) -> &'static str {
        "linux-portal-global-shortcuts"
    }

    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        if let Some(previous) = self
            .session
            .lock()
            .map_err(|_| PlatformError::Unavailable("快捷键会话锁已损坏".into()))?
            .take()
        {
            let _ = self.close_path(&previous);
        }
        let token = format!("nuxshot_{}", std::process::id());
        let options = HashMap::from([
            (
                "handle_token".to_owned(),
                OwnedValue::from(Str::from(format!("{token}_request").as_str())),
            ),
            (
                "session_handle_token".to_owned(),
                OwnedValue::from(Str::from(format!("{token}_session").as_str())),
            ),
        ]);
        let proxy = Proxy::new(&self.connection, PORTAL, OBJECT, GLOBAL_SHORTCUTS)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let request: OwnedObjectPath = proxy
            .call("CreateSession", &(options,))
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        let session = Self::session_path(&self.response(&request)?)?;
        let shortcuts = bindings
            .iter()
            .filter(|binding| !binding.accelerator.is_empty())
            .map(|binding| {
                let options = HashMap::from([
                    (
                        "description".to_owned(),
                        OwnedValue::from(Str::from(binding.action.as_str())),
                    ),
                    (
                        "preferred_trigger".to_owned(),
                        OwnedValue::from(Str::from(Self::trigger(&binding.accelerator).as_str())),
                    ),
                ]);
                (binding.id.clone(), options)
            })
            .collect::<Vec<_>>();
        let request_options: HashMap<String, OwnedValue> = HashMap::new();
        let request: OwnedObjectPath = proxy
            .call(
                "BindShortcuts",
                &(&session, &shortcuts, "", request_options),
            )
            .map_err(|error| PlatformError::Unavailable(error.to_string()))?;
        self.response(&request)?;
        *self
            .session
            .lock()
            .map_err(|_| PlatformError::Unavailable("快捷键会话锁已损坏".into()))? = Some(session);
        Ok(())
    }

    fn unregister(&self) -> Result<(), PlatformError> {
        let previous = self
            .session
            .lock()
            .map_err(|_| PlatformError::Unavailable("快捷键会话锁已损坏".into()))?
            .take();
        if let Some(previous) = previous {
            self.close_path(&previous)?;
        }
        Ok(())
    }
}

pub enum LinuxShortcuts {
    Kde(KdeGlobalShortcuts),
    Portal(PortalGlobalShortcuts),
}

impl LinuxShortcuts {
    pub fn new(connection: Connection) -> Self {
        match PortalGlobalShortcuts::connect(connection.clone()) {
            Ok(portal) => Self::Portal(portal),
            Err(_) => Self::Kde(KdeGlobalShortcuts::new(connection)),
        }
    }

    pub fn start_listener(
        &self,
        on_action: impl FnMut(ShortcutAction) + Send + 'static,
    ) -> Result<std::thread::JoinHandle<()>, PlatformError> {
        match self {
            Self::Kde(provider) => {
                crate::shortcuts::start_listener(provider.connection.clone(), on_action)
                    .map_err(|error| PlatformError::Unavailable(error.to_string()))
            }
            Self::Portal(provider) => provider.start_listener(on_action),
        }
    }
}

impl ShortcutProvider for LinuxShortcuts {
    fn id(&self) -> &'static str {
        match self {
            Self::Kde(provider) => provider.id(),
            Self::Portal(provider) => provider.id(),
        }
    }

    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        match self {
            Self::Kde(provider) => provider.register(bindings),
            Self::Portal(provider) => provider.register(bindings),
        }
    }

    fn unregister(&self) -> Result<(), PlatformError> {
        match self {
            Self::Kde(provider) => provider.unregister(),
            Self::Portal(provider) => provider.unregister(),
        }
    }
}

impl KdeGlobalShortcuts {
    pub fn new(connection: Connection) -> Self {
        Self { connection }
    }
}

impl ShortcutProvider for KdeGlobalShortcuts {
    fn id(&self) -> &'static str {
        "linux-kglobalaccel"
    }

    fn register(&self, bindings: &[ShortcutBinding]) -> Result<(), PlatformError> {
        crate::shortcuts::apply_bindings(&self.connection, bindings)
            .map_err(|error| PlatformError::Unavailable(error.to_string()))
    }
}
