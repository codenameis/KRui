//! Straight-alpha PNG export from premultiplied RGBA8 framebuffers.

/// Encodes a premultiplied RGBA8 framebuffer to a straight-alpha PNG file via `image`.
#[cfg(feature = "image-decode")]
pub(crate) fn save_premultiplied_rgba_png(
    width: u32,
    height: u32,
    premul_rgba: &[u8],
    path: impl AsRef<std::path::Path>,
) -> Result<(), String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "PNG dimensions overflow".to_string())?;
    if premul_rgba.len() < expected {
        return Err("Insufficient RGBA buffer length for PNG".to_string());
    }
    let mut straight = Vec::with_capacity(expected);
    for &[r, g, b, a] in premul_rgba[..expected].as_chunks::<4>().0 {
        match a {
            255 | 0 => straight.extend_from_slice(&[r, g, b, a]),
            alpha => {
                let a16 = u16::from(alpha);
                let half = a16 / 2;
                let ur = ((u16::from(r) * 255 + half) / a16).min(255) as u8;
                let ug = ((u16::from(g) * 255 + half) / a16).min(255) as u8;
                let ub = ((u16::from(b) * 255 + half) / a16).min(255) as u8;
                straight.extend_from_slice(&[ur, ug, ub, a]);
            }
        }
    }
    image::save_buffer_with_format(
        path,
        &straight,
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("Failed to save PNG: {e}"))
}

#[cfg(not(feature = "image-decode"))]
pub(crate) fn save_premultiplied_rgba_png(
    _width: u32,
    _height: u32,
    _premul_rgba: &[u8],
    _path: impl AsRef<std::path::Path>,
) -> Result<(), String> {
    Err("PNG export requires the `image-decode` feature".to_string())
}
