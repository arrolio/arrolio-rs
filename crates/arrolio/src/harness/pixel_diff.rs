//! Visual PDF comparison mirroring Ruby `Arrolio::Harness::PixelDiff`.
//!
//! Rasterizes both PDFs via `pdftoppm -png -r <dpi>`, then measures each
//! page image's dimensions (read with the `png` crate in place of the
//! Ruby gem's `sips` probe) and file size. Page similarity is
//! `dimension_similarity * 0.6 + file_size_similarity * 0.4`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Whether `pdftoppm` (poppler) is available on `PATH`.
pub fn pdftoppm_available() -> bool {
    super::tool_on_path("pdftoppm")
}

/// Overall pixel-diff result.
#[derive(Debug, Clone, PartialEq)]
pub struct PixelDiffResult {
    pub ours_pages: usize,
    pub theirs_pages: usize,
    pub per_page_similarity: Vec<f64>,
    pub overall_similarity: f64,
}

/// Dimensions and byte size of one rasterized page image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageStats {
    pub width: u32,
    pub height: u32,
    pub size: Option<u64>,
}

impl ImageStats {
    /// Reads a PNG image's dimensions with the `png` crate and its file
    /// size. Missing or unreadable files yield zero dimensions and no size.
    pub fn read(path: &Path) -> Self {
        if !path.exists() {
            return Self {
                width: 0,
                height: 0,
                size: None,
            };
        }
        let size = fs::metadata(path).ok().map(|metadata| metadata.len());
        let dimensions = png_dimensions(path).unwrap_or((0, 0));
        Self {
            width: dimensions.0,
            height: dimensions.1,
            size,
        }
    }
}

fn png_dimensions(path: &Path) -> Option<(u32, u32)> {
    let bytes = fs::read(path).ok()?;
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    Some((info.width, info.height))
}

/// Compares two PDFs by rasterizing corresponding pages to PNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PixelDiff {
    ours_path: String,
    theirs_path: String,
    dpi: u32,
}

impl PixelDiff {
    /// Builds a pixel diff at the default 72 DPI.
    pub fn new(ours_path: impl Into<String>, theirs_path: impl Into<String>) -> Self {
        Self {
            ours_path: ours_path.into(),
            theirs_path: theirs_path.into(),
            dpi: 72,
        }
    }

    /// Sets the rasterization resolution in DPI.
    pub fn with_dpi(mut self, dpi: u32) -> Self {
        self.dpi = dpi;
        self
    }

    pub fn ours_path(&self) -> &str {
        &self.ours_path
    }

    pub fn theirs_path(&self) -> &str {
        &self.theirs_path
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Rasterizes both PDFs and compares corresponding pages. Returns the
    /// empty result when neither PDF yields images (missing files, missing
    /// `pdftoppm`, or rasterization failure).
    pub fn call(&self) -> PixelDiffResult {
        let ours = self.rasterize(&self.ours_path);
        let theirs = self.rasterize(&self.theirs_path);
        if ours.is_empty() && theirs.is_empty() {
            return PixelDiffResult {
                ours_pages: 0,
                theirs_pages: 0,
                per_page_similarity: Vec::new(),
                overall_similarity: 0.0,
            };
        }
        let per_page = compare_pages(&ours, &theirs);
        let total: f64 = per_page.iter().sum();
        let overall = total / per_page.len().max(1) as f64;
        PixelDiffResult {
            ours_pages: ours.len(),
            theirs_pages: theirs.len(),
            per_page_similarity: per_page,
            overall_similarity: overall,
        }
    }

    fn rasterize(&self, pdf_path: &str) -> Vec<ImageStats> {
        if !Path::new(pdf_path).exists() || !pdftoppm_available() {
            return Vec::new();
        }
        let dir = unique_temp_dir();
        if fs::create_dir_all(&dir).is_err() {
            return Vec::new();
        }
        let stats = self.rasterize_into(&dir, pdf_path);
        let _ = fs::remove_dir_all(&dir);
        stats
    }

    fn rasterize_into(&self, dir: &Path, pdf_path: &str) -> Vec<ImageStats> {
        let prefix = dir.join("page");
        let status = Command::new("pdftoppm")
            .args(["-png", "-r", &self.dpi.to_string(), "-q", pdf_path])
            .arg(&prefix)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let Ok(status) = status else {
            return Vec::new();
        };
        if !status.success() {
            return Vec::new();
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    return false;
                };
                name.starts_with("page-") && name.ends_with(".png")
            })
            .collect();
        paths.sort();
        paths.iter().map(|path| ImageStats::read(path)).collect()
    }
}

fn compare_pages(ours: &[ImageStats], theirs: &[ImageStats]) -> Vec<f64> {
    let max_pages = ours.len().max(theirs.len());
    (0..max_pages)
        .map(|index| compare_page_images(ours.get(index), theirs.get(index)))
        .collect()
}

/// Compares one page's image stats: 0.0 when either page is missing or has
/// zero width, otherwise `dimension_similarity * 0.6 +
/// file_size_similarity * 0.4`.
pub fn compare_page_images(ours: Option<&ImageStats>, theirs: Option<&ImageStats>) -> f64 {
    let (Some(ours), Some(theirs)) = (ours, theirs) else {
        return 0.0;
    };
    if ours.width == 0 || theirs.width == 0 {
        return 0.0;
    }
    dimension_similarity(ours, theirs) * 0.6 + file_size_similarity(ours, theirs) * 0.4
}

/// `1.0 - ((width_diff + height_diff) / 2.0)` with each diff relative to
/// the larger of the two dimensions (minimum 1).
pub fn dimension_similarity(a: &ImageStats, b: &ImageStats) -> f64 {
    let width_diff = a.width.abs_diff(b.width) as f64 / a.width.max(b.width).max(1) as f64;
    let height_diff = a.height.abs_diff(b.height) as f64 / a.height.max(b.height).max(1) as f64;
    1.0 - ((width_diff + height_diff) / 2.0)
}

/// Ratio of the smaller file size to the larger; 1.0 for equal sizes
/// (including both absent) and 0.0 when either size is absent or zero.
pub fn file_size_similarity(a: &ImageStats, b: &ImageStats) -> f64 {
    if a.size == b.size {
        return 1.0;
    }
    let (Some(a_size), Some(b_size)) = (a.size, b.size) else {
        return 0.0;
    };
    if a_size == 0 || b_size == 0 {
        return 0.0;
    }
    a_size.min(b_size) as f64 / a_size.max(b_size) as f64
}

fn unique_temp_dir() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "arrolio-pixeldiff-{}-{nanos}-{count}",
        std::process::id()
    ))
}
