//! Page artifacts and spooled page stores for streaming finalization.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::canonical::canonical_compact_json;
use crate::error::{ModelError, Result};
use crate::pps::PagePresentation;
use crate::provenance;

/// Maximum number of pages accepted by a spooled store.
pub const MAX_SPOOL_PAGES: usize = 1_000_000;

static NEXT_STORE_ID: AtomicU64 = AtomicU64::new(0);

/// An immutable rendered-page artifact: the lowered PPS page plus page
/// geometry and its canonical digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageArtifact {
    /// 1-based page number (strictly sequential in a store).
    pub page: u32,
    /// Media-box width in points.
    pub width: f64,
    /// Media-box height in points.
    pub height: f64,
    /// Lowered PPS presentation for this page.
    pub pps: PagePresentation,
    /// SHA-256 hex digest of the canonical PPS page JSON.
    pub digest: String,
}

impl PageArtifact {
    /// Builds an artifact and computes its canonical digest.
    pub fn new(page: u32, width: f64, height: f64, pps: PagePresentation) -> Result<Self> {
        let canonical = canonical_compact_json(&pps)?;
        let digest = provenance::sha256_hex(canonical.as_bytes());
        Ok(Self {
            page,
            width,
            height,
            pps,
            digest,
        })
    }
}

struct FileStore {
    dir: PathBuf,
}

impl Drop for FileStore {
    fn drop(&mut self) {
        // The directory was created by `PageStore::file` with a unique name
        // under the system temp directory and is owned exclusively by this
        // store; removing it drops only our own spool files.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

enum Backing {
    /// Structs held in memory (fast local finalization).
    Memory(Vec<PageArtifact>),
    /// Canonical JSON bytes held in memory (wasm/no-filesystem spool).
    Wasm(Vec<Vec<u8>>),
    /// One canonical JSON file per page in a private temp directory.
    File(FileStore),
}

/// Spooled storage for emitted page artifacts.
pub struct PageStore {
    backing: Backing,
    len: usize,
}

impl fmt::Debug for PageStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PageStore")
            .field("kind", &self.kind())
            .field("len", &self.len)
            .finish()
    }
}

impl PageStore {
    /// In-memory store keeping typed artifacts.
    pub fn memory() -> Self {
        Self {
            backing: Backing::Memory(Vec::new()),
            len: 0,
        }
    }

    /// Memory store keeping canonical JSON bytes (for wasm builds without a
    /// filesystem spool).
    pub fn wasm() -> Self {
        Self {
            backing: Backing::Wasm(Vec::new()),
            len: 0,
        }
    }

    /// File spool in a private temporary directory owned by this store.
    pub fn file() -> Result<Self> {
        let id = NEXT_STORE_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("arrolio-stream-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|error| {
            ModelError::Stream(format!(
                "cannot create page-store spool directory `{}`: {error}",
                dir.display()
            ))
        })?;
        Ok(Self {
            backing: Backing::File(FileStore { dir }),
            len: 0,
        })
    }

    /// Store backing kind: `"memory"`, `"wasm"`, or `"file"`.
    pub fn kind(&self) -> &'static str {
        match self.backing {
            Backing::Memory(_) => "memory",
            Backing::Wasm(_) => "wasm",
            Backing::File(_) => "file",
        }
    }

    /// Number of stored pages.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether no page has been stored yet.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Appends the next page; page numbers must be sequential starting at 1.
    pub fn push(&mut self, artifact: PageArtifact) -> Result<()> {
        if self.len >= MAX_SPOOL_PAGES {
            return Err(ModelError::StreamLimit(format!(
                "page store limit {MAX_SPOOL_PAGES} reached"
            )));
        }
        let expected = u32::try_from(self.len + 1).unwrap_or(u32::MAX);
        if artifact.page != expected {
            return Err(ModelError::Stream(format!(
                "page {} pushed where page {expected} was expected",
                artifact.page
            )));
        }
        match &mut self.backing {
            Backing::Memory(pages) => pages.push(artifact),
            Backing::Wasm(pages) => {
                let canonical = canonical_compact_json(&artifact)?;
                pages.push(canonical.into_bytes());
            }
            Backing::File(store) => {
                let canonical = canonical_compact_json(&artifact)?;
                let path = store.dir.join(format!("page-{:06}.json", artifact.page));
                std::fs::write(&path, canonical.as_bytes()).map_err(|error| {
                    ModelError::Stream(format!(
                        "cannot write page spool `{}`: {error}",
                        path.display()
                    ))
                })?;
            }
        }
        self.len += 1;
        Ok(())
    }

    /// Reads the page at zero-based `index`.
    pub fn get(&self, index: usize) -> Result<PageArtifact> {
        if index >= self.len {
            return Err(ModelError::Stream(format!(
                "page index {index} out of range (store has {} pages)",
                self.len
            )));
        }
        match &self.backing {
            Backing::Memory(pages) => Ok(pages[index].clone()),
            Backing::Wasm(pages) => {
                let text = std::str::from_utf8(&pages[index])
                    .map_err(|error| ModelError::Stream(format!("corrupt page spool: {error}")))?;
                serde_json::from_str(text)
                    .map_err(|error| ModelError::Stream(format!("corrupt page spool: {error}")))
            }
            Backing::File(store) => {
                let page = index + 1;
                let path = store.dir.join(format!("page-{page:06}.json"));
                let text = std::fs::read_to_string(&path).map_err(|error| {
                    ModelError::Stream(format!(
                        "cannot read page spool `{}`: {error}",
                        path.display()
                    ))
                })?;
                serde_json::from_str(&text)
                    .map_err(|error| ModelError::Stream(format!("corrupt page spool: {error}")))
            }
        }
    }

    /// Reads every stored page in order.
    pub fn pages(&self) -> Result<Vec<PageArtifact>> {
        let mut pages = Vec::with_capacity(self.len);
        for index in 0..self.len {
            pages.push(self.get(index)?);
        }
        Ok(pages)
    }
}
