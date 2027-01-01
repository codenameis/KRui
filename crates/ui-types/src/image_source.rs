//! Raster image handles (`ImageId`, `DecodedImage`), external GPU texture slots, and [`ImageSource`].

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

/// Opaque unique handle identifying a decoded [`DecodedImage`] texture in GPU/SW caches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

/// Opaque host-owned external GPU texture slot identifier (`VkImage` / `SurfaceTexture` / engine pass).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExternalTextureId(pub u32);

/// Decoded RGBA8 raster image payload shared via `Arc<[u8]>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    /// Stable cache key for this image instance.
    pub id: ImageId,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Tightly packed row-major straight RGBA8 bytes (`width * height * 4`).
    pub rgba8: Arc<[u8]>,
}

impl DecodedImage {
    /// Decodes PNG, JPEG, or WebP bytes into a premultiplication-ready straight RGBA8 image.
    ///
    /// Enforces defensive dimension (`<= 16384x16384`) and allocation (`<= 256 MiB`) limits.
    #[cfg(feature = "image-decode")]
    pub fn from_encoded_bytes(bytes: &[u8]) -> Result<Self, String> {
        const MAX_RGBA_BYTES: usize = 256 * 1024 * 1024;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16_384);
        limits.max_image_height = Some(16_384);
        limits.max_alloc = Some(MAX_RGBA_BYTES as u64);
        let mut dim_reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| format!("Failed to inspect image format: {e}"))?;
        dim_reader.limits(limits.clone());
        let (dim_w, dim_h) = dim_reader
            .into_dimensions()
            .map_err(|e| format!("Failed to read image dimensions: {e}"))?;
        if dim_w == 0 || dim_h == 0 || dim_w > 16_384 || dim_h > 16_384 {
            return Err(format!("Image dimensions {dim_w}x{dim_h} exceed limits"));
        }
        let rgba_bytes = (dim_w as usize)
            .checked_mul(dim_h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "Image dimensions overflow usize".to_string())?;
        if rgba_bytes > MAX_RGBA_BYTES {
            return Err(format!(
                "Decoded RGBA8 size {rgba_bytes} bytes exceeds 256 MiB limit"
            ));
        }
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| format!("Failed to inspect image format: {e}"))?;
        reader.limits(limits);
        let dyn_img = reader
            .decode()
            .map_err(|e| format!("Failed to decode image bytes: {e}"))?;
        let rgba = dyn_img.into_rgba8();
        let (width, height) = rgba.dimensions();
        Self::from_rgba8(width, height, rgba.into_raw())
    }

    /// Wraps raw straight RGBA8 pixels, validating dimensions and buffer byte length.
    pub fn from_rgba8(width: u32, height: u32, rgba8: Vec<u8>) -> Result<Self, String> {
        const MAX_RGBA_BYTES: usize = 256 * 1024 * 1024;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "Image dimensions overflow usize".to_string())?;
        if width == 0 || height == 0 || expected > MAX_RGBA_BYTES || rgba8.len() != expected {
            return Err(format!(
                "Invalid RGBA8 image buffer: expected {expected} bytes for {width}x{height}, got {}",
                rgba8.len()
            ));
        }
        Ok(Self {
            id: ImageId(NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed)),
            width,
            height,
            rgba8: Arc::from(rgba8),
        })
    }

    /// Reuses the underlying `Arc<[u8]>` buffer in-place when uniquely owned (`strong_count == 1`)
    /// and matching `(width, height)`, copying `rgba8` and advancing `self.id` for cache invalidation.
    pub fn try_reuse_rgba8(&mut self, width: u32, height: u32, rgba8: &[u8]) -> bool {
        if self.width != width || self.height != height || self.rgba8.len() != rgba8.len() {
            return false;
        }
        let Some(buf) = Arc::get_mut(&mut self.rgba8) else {
            return false;
        };
        buf.copy_from_slice(rgba8);
        self.id = ImageId(NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed));
        true
    }
}

/// Source backing a `DrawPrimitive::Image` or `CanvasCommand::DrawImage` draw call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageSource {
    /// CPU-decoded raster image (`<img>`).
    Decoded(DecodedImage),
    /// Host-owned external GPU texture slot (`ExternalTexture`).
    External {
        /// Registered slot identifier.
        id: ExternalTextureId,
        /// Intrinsic texture width in pixels.
        width: u32,
        /// Intrinsic texture height in pixels.
        height: u32,
    },
}

impl From<DecodedImage> for ImageSource {
    fn from(image: DecodedImage) -> Self {
        Self::Decoded(image)
    }
}

impl ImageSource {
    /// Returns intrinsic pixel `(width, height)`.
    pub const fn intrinsic_dimensions(&self) -> (u32, u32) {
        match self {
            Self::Decoded(img) => (img.width, img.height),
            Self::External { width, height, .. } => (*width, *height),
        }
    }
}
