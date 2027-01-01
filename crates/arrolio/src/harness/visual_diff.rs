//! Deterministic raster preview and visual-diff essentials.
//!
//! Clean-room subset informed by the DesignCraft renderer's headless
//! helpers (image decode/premultiply/export and pixel comparison); the UI
//! renderer (`vello_cpu`), PDF rasterizer and proofing color engine stay out
//! of the Arrolio core (PDF emission belongs to eikogram-pdf). See
//! `docs/render-preview-audit.md` for the module-by-module decision record.

use std::io::Cursor;

use crate::error::{ModelError, Result};

/// Maximum image side accepted by the preview/diff helpers (pixels), matching
/// the DesignCraft renderer bound.
pub const MAX_SIDE: u32 = u16::MAX as u32 + 1 - 512;

/// Maximum total pixels accepted by the preview/diff helpers.
pub const MAX_PIXELS: u64 = 1 << 29;

/// Straight-alpha RGBA8 raster image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RasterImage {
    /// Builds an RGBA8 image, validating dimensions and buffer length.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self> {
        let expected = validate_dimensions(width, height)?;
        if pixels.len() as u64 != expected {
            return Err(ModelError::Validation(format!(
                "RGBA buffer for {width}x{height} must be {expected} bytes, got {}",
                pixels.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Image width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Straight RGBA8 pixel bytes (row-major, `width * height * 4`).
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Consumes the image and returns the RGBA8 bytes.
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// Decodes PNG bytes into a straight RGBA8 image, expanding palette,
    /// sub-byte grayscale and 16-bit samples to 8-bit channels. Dimensions
    /// are bounded by [`MAX_SIDE`] and [`MAX_PIXELS`] before decoding.
    pub fn from_png_bytes(bytes: &[u8]) -> Result<Self> {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(
            png::Transformations::EXPAND
                | png::Transformations::STRIP_16
                | png::Transformations::ALPHA,
        );
        let mut reader = decoder
            .read_info()
            .map_err(|error| ModelError::Validation(format!("invalid PNG: {error}")))?;
        let width = reader.info().width;
        let height = reader.info().height;
        let _ = validate_dimensions(width, height)?;
        let Some(buffer_size) = reader.output_buffer_size() else {
            return Err(ModelError::Validation(
                "PNG image exceeds decoder limits".to_string(),
            ));
        };
        let mut buffer = vec![0u8; buffer_size];
        let frame = reader
            .next_frame(&mut buffer)
            .map_err(|error| ModelError::Validation(format!("PNG decode failed: {error}")))?;
        let data = &buffer[..frame.buffer_size()];
        let rgba = match frame.color_type {
            png::ColorType::Rgba => data.to_vec(),
            png::ColorType::Rgb => expand_rgb(data),
            png::ColorType::Grayscale => expand_gray(data),
            png::ColorType::GrayscaleAlpha => expand_gray_alpha(data),
            png::ColorType::Indexed => {
                return Err(ModelError::Validation(
                    "PNG indexed output was not expanded".to_string(),
                ))
            }
        };
        Self::new(frame.width, frame.height, rgba)
    }

    /// Encodes the image as deterministic 8-bit RGBA PNG bytes.
    pub fn to_png_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|error| ModelError::Validation(format!("PNG encode failed: {error}")))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|error| ModelError::Validation(format!("PNG encode failed: {error}")))?;
        }
        Ok(out)
    }

    /// RGB pixels composited over an opaque white background (Rec. 601 luma
    /// helpers and preview export use the same composite).
    pub fn to_rgb_on_white(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 3);
        for pixel in self.pixels.as_chunks::<4>().0 {
            let alpha = u32::from(pixel[3]);
            for channel in &pixel[..3] {
                out.push(((u32::from(*channel) * alpha + 255 * (255 - alpha)) / 255) as u8);
            }
        }
        out
    }

    /// Rec. 601 luma values on white, one byte per pixel.
    pub fn to_gray(&self) -> Vec<u8> {
        let rgb = self.to_rgb_on_white();
        rgb.as_chunks::<3>()
            .0
            .iter()
            .map(|rgb| {
                ((u32::from(rgb[0]) * 299
                    + u32::from(rgb[1]) * 587
                    + u32::from(rgb[2]) * 114
                    + 500)
                    / 1000) as u8
            })
            .collect()
    }

    /// Crops a sub-rectangle; bounds are checked.
    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Result<Self> {
        let right = x
            .checked_add(width)
            .ok_or_else(|| ModelError::Validation("crop rectangle overflow".to_string()))?;
        let bottom = y
            .checked_add(height)
            .ok_or_else(|| ModelError::Validation("crop rectangle overflow".to_string()))?;
        if right > self.width || bottom > self.height {
            return Err(ModelError::Validation(format!(
                "crop rectangle {x},{y} {width}x{height} exceeds image {}x{}",
                self.width, self.height
            )));
        }
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in y..bottom {
            let start = (row as usize * self.width as usize + x as usize) * 4;
            pixels.extend_from_slice(&self.pixels[start..start + width as usize * 4]);
        }
        Self::new(width, height, pixels)
    }
}

fn validate_dimensions(width: u32, height: u32) -> Result<u64> {
    if width == 0 || height == 0 {
        return Err(ModelError::Validation(format!(
            "image dimensions must be positive, got {width}x{height}"
        )));
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(ModelError::Validation(format!(
            "image side exceeds maximum {MAX_SIDE}: {width}x{height}"
        )));
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ModelError::Validation(format!(
            "image exceeds maximum {MAX_PIXELS} pixels: {width}x{height}"
        )));
    }
    pixels
        .checked_mul(4)
        .ok_or_else(|| ModelError::Validation("image byte size overflow".to_string()))
}

fn expand_rgb(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 3 * 4);
    for pixel in data.as_chunks::<3>().0 {
        out.extend_from_slice(pixel);
        out.push(255);
    }
    out
}

fn expand_gray(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4);
    for value in data {
        out.extend_from_slice(&[*value, *value, *value, 255]);
    }
    out
}

fn expand_gray_alpha(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 2);
    for pixel in data.as_chunks::<2>().0 {
        out.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
    }
    out
}

/// Pixel comparison options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualDiffOptions {
    /// Maximum per-channel difference (0-255) tolerated as a matching pixel.
    pub channel_tolerance: u8,
}

impl Default for VisualDiffOptions {
    fn default() -> Self {
        Self {
            channel_tolerance: 16,
        }
    }
}

/// Result of comparing two same-sized RGBA images.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualDiffResult {
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    pub differing_pixels: u64,
    /// Fraction of pixels within tolerance (`1.0` for identical images).
    pub similarity: f64,
    /// Mean absolute channel difference (0-255 scale) on white-composited RGB.
    pub mean_absolute_error: f64,
    /// Largest single-channel difference observed.
    pub max_channel_difference: u8,
    pub channel_tolerance: u8,
}

fn composite_pixel(pixel: &[u8]) -> [u8; 3] {
    let alpha = u32::from(pixel[3]);
    [
        ((u32::from(pixel[0]) * alpha + 255 * (255 - alpha)) / 255) as u8,
        ((u32::from(pixel[1]) * alpha + 255 * (255 - alpha)) / 255) as u8,
        ((u32::from(pixel[2]) * alpha + 255 * (255 - alpha)) / 255) as u8,
    ]
}

fn pixel_difference(ours: &[u8], theirs: &[u8]) -> u8 {
    let left = composite_pixel(ours);
    let right = composite_pixel(theirs);
    let mut maximum = 0u8;
    for channel in 0..3 {
        maximum = maximum.max(left[channel].abs_diff(right[channel]));
    }
    maximum
}

fn check_comparable(ours: &RasterImage, theirs: &RasterImage) -> Result<()> {
    if ours.width != theirs.width || ours.height != theirs.height {
        return Err(ModelError::Validation(format!(
            "image dimensions differ: {}x{} vs {}x{}",
            ours.width, ours.height, theirs.width, theirs.height
        )));
    }
    Ok(())
}

/// Compares two equal-sized images on white-composited RGB channels.
pub fn compare_rasters(
    ours: &RasterImage,
    theirs: &RasterImage,
    options: VisualDiffOptions,
) -> Result<VisualDiffResult> {
    check_comparable(ours, theirs)?;
    let total_pixels = u64::from(ours.width) * u64::from(ours.height);
    let mut differing_pixels = 0u64;
    let mut sum_channel_difference = 0u128;
    let mut max_channel_difference = 0u8;
    for (left, right) in ours
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(theirs.pixels.as_chunks::<4>().0.iter())
    {
        let left_rgb = composite_pixel(left);
        let right_rgb = composite_pixel(right);
        let mut pixel_max = 0u8;
        for channel in 0..3 {
            let difference = left_rgb[channel].abs_diff(right_rgb[channel]);
            pixel_max = pixel_max.max(difference);
            sum_channel_difference += u128::from(difference);
        }
        if pixel_max > options.channel_tolerance {
            differing_pixels += 1;
        }
        max_channel_difference = max_channel_difference.max(pixel_max);
    }
    let similarity = if total_pixels == 0 {
        1.0
    } else {
        1.0 - (differing_pixels as f64 / total_pixels as f64)
    };
    let mean_absolute_error = if total_pixels == 0 {
        0.0
    } else {
        sum_channel_difference as f64 / (total_pixels as f64 * 3.0)
    };
    Ok(VisualDiffResult {
        width: ours.width,
        height: ours.height,
        total_pixels,
        differing_pixels,
        similarity,
        mean_absolute_error,
        max_channel_difference,
        channel_tolerance: options.channel_tolerance,
    })
}

/// Builds a deterministic diff mask: white for matching pixels, red for
/// pixels whose difference exceeds `channel_tolerance`.
pub fn diff_mask(
    ours: &RasterImage,
    theirs: &RasterImage,
    options: VisualDiffOptions,
) -> Result<RasterImage> {
    check_comparable(ours, theirs)?;
    let mut pixels = Vec::with_capacity(ours.pixels.len());
    for (left, right) in ours
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(theirs.pixels.as_chunks::<4>().0.iter())
    {
        if pixel_difference(left, right) > options.channel_tolerance {
            pixels.extend_from_slice(&[255, 0, 0, 255]);
        } else {
            pixels.extend_from_slice(&[255, 255, 255, 255]);
        }
    }
    RasterImage::new(ours.width, ours.height, pixels)
}

/// Decodes two PNG images and compares them.
pub fn compare_png_bytes(
    ours_png: &[u8],
    theirs_png: &[u8],
    options: VisualDiffOptions,
) -> Result<VisualDiffResult> {
    let ours = RasterImage::from_png_bytes(ours_png)?;
    let theirs = RasterImage::from_png_bytes(theirs_png)?;
    compare_rasters(&ours, &theirs, options)
}

/// Builds the diff-mask PNG for two PNG images.
pub fn diff_mask_png(
    ours_png: &[u8],
    theirs_png: &[u8],
    options: VisualDiffOptions,
) -> Result<Vec<u8>> {
    let ours = RasterImage::from_png_bytes(ours_png)?;
    let theirs = RasterImage::from_png_bytes(theirs_png)?;
    diff_mask(&ours, &theirs, options)?.to_png_bytes()
}
