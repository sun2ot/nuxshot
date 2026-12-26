//! Platform-neutral PNG codec used by native providers.
//!
//! Provider modules must not depend on the Linux Cairo editor surface. This
//! small codec keeps file interchange available on Windows and macOS while
//! preserving the shared RGBA contract.

use super::core::{PixelBuffer, PlatformError};
use std::path::Path;

pub fn load_png(path: &Path) -> Result<PixelBuffer, PlatformError> {
    let image = image::ImageReader::open(path)
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?
        .decode()
        .map_err(|error| PlatformError::Unavailable(error.to_string()))?
        .into_rgba8();
    PixelBuffer::new(image.width(), image.height(), image.into_raw())
}

pub fn save_png(image: &PixelBuffer, path: &Path) -> Result<(), PlatformError> {
    let buffer = image::RgbaImage::from_raw(image.width, image.height, image.rgba.clone())
        .ok_or(PlatformError::InvalidData("invalid RGBA image dimensions"))?;
    buffer
        .save(path)
        .map_err(|error| PlatformError::Unavailable(error.to_string()))
}
