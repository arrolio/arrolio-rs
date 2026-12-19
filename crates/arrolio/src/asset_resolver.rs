//! Asset path resolution mirroring Ruby `Arrolio::AssetResolver`.

use std::path::{Component, Path, PathBuf};

/// Resolves relative asset references against a list of base directories.
/// Absolute paths and URLs pass through untouched; unresolved references
/// fall back to the original source string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetResolver {
    base_dirs: Vec<String>,
}

impl AssetResolver {
    pub fn new<I, S>(base_dirs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let base_dirs = base_dirs
            .into_iter()
            .map(|directory| expand_path(directory.as_ref()))
            .collect();
        Self { base_dirs }
    }

    pub fn base_dirs(&self) -> &[String] {
        &self.base_dirs
    }

    pub fn resolve(&self, source: &str) -> String {
        if source.is_empty() || is_absolute(source) {
            return source.to_string();
        }
        for base_dir in &self.base_dirs {
            let candidate = Path::new(base_dir).join(source);
            if candidate.exists() {
                return candidate.to_string_lossy().into_owned();
            }
        }
        source.to_string()
    }

    /// `resolve` for an optional source, preserving `None` (`nil` in Ruby).
    pub fn resolve_optional(&self, source: Option<&str>) -> Option<String> {
        source.map(|value| self.resolve(value))
    }

    /// Builds a resolver whose base directories are the input document's
    /// parent directory plus any extras.
    pub fn from_input_path<T: AsRef<str>>(input_path: Option<&str>, extra: &[T]) -> Self {
        let mut directories: Vec<String> = Vec::new();
        if let Some(input_path) = input_path {
            let expanded = expand_path(input_path);
            if let Some(parent) = Path::new(&expanded).parent() {
                directories.push(parent.to_string_lossy().into_owned());
            }
        }
        for entry in extra {
            directories.push(entry.as_ref().to_string());
        }
        Self::new(directories)
    }
}

fn is_absolute(source: &str) -> bool {
    source.starts_with('/') || source.starts_with("http://") || source.starts_with("https://")
}

fn expand_path(source: &str) -> String {
    let candidate = if let Some(rest) = source.strip_prefix("~/") {
        match std::env::var("HOME") {
            Ok(home) => PathBuf::from(home).join(rest),
            Err(_) => PathBuf::from(source),
        }
    } else if source == "~" {
        match std::env::var("HOME") {
            Ok(home) => PathBuf::from(home),
            Err(_) => PathBuf::from(source),
        }
    } else {
        PathBuf::from(source)
    };
    let joined = if candidate.is_absolute() {
        candidate
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&candidate))
            .unwrap_or(candidate)
    };
    normalize_path(&joined).to_string_lossy().into_owned()
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}
