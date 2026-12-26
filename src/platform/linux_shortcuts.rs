//! KDE global shortcut adapter.

use super::{
    core::{PlatformError, ShortcutBinding},
    sdk::ShortcutProvider,
};
use zbus::blocking::Connection;

pub struct KdeGlobalShortcuts {
    connection: Connection,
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
