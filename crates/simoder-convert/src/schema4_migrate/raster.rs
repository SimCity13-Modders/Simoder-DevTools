#![forbid(unsafe_code)]

//! PNG encoding for the migrated L16 and RGB8 region rasters.

use super::*;

/// Encode an L16 greyscale PNG (`side × side` words).
pub(super) fn encode_l16_png(words: &[u16], side: u32) -> Result<Vec<u8>, MigrateError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder
            .write_header()
            .map_err(|error| MigrateError::InvalidInput(format!("PNG header: {error}")))?;
        let mut bytes = Vec::with_capacity(words.len() * 2);
        for word in words {
            bytes.extend_from_slice(&word.to_be_bytes());
        }
        writer
            .write_image_data(&bytes)
            .map_err(|error| MigrateError::InvalidInput(format!("PNG data: {error}")))?;
    }
    Ok(out)
}

/// Encode an RGB8 PNG (`side × side`; 3 bytes per pixel: R=soil, G=forest, B=groundwater).
pub(super) fn encode_rgb8_png(rgb: &[u8], side: u32) -> Result<Vec<u8>, MigrateError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| MigrateError::InvalidInput(format!("PNG header: {error}")))?;
        writer
            .write_image_data(rgb)
            .map_err(|error| MigrateError::InvalidInput(format!("PNG data: {error}")))?;
    }
    Ok(out)
}
