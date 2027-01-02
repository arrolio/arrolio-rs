//! Scans font directories for TrueType files and indexes family names to
//! file paths, mirroring Ruby `Arrolio::FontScanner`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use ttf_parser::PlatformId;

/// Default font directories (same list as Ruby
/// `FontScanner::FONT_DIRECTORIES`).
pub fn default_directories() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut directories = Vec::new();
    if let Some(home) = &home {
        directories.push(home.join(".fontist").join("fonts"));
    }
    directories.push(PathBuf::from("/Library/Fonts"));
    directories.push(PathBuf::from("/System/Library/Fonts"));
    if let Some(home) = &home {
        directories.push(home.join("Library").join("Fonts"));
    }
    directories
}

/// Information extracted from a font's `name` and `OS/2` tables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontInfo {
    pub names: Vec<String>,
    pub family: Option<String>,
    pub weight: Option<u16>,
    pub style_suffix: Option<String>,
}

/// Reads the name-table family variants, `OS/2` weight and the
/// synthesised Bold/Italic style suffix of the first face. Returns `None`
/// when the file is not a parseable font or has no name table.
pub fn read_font_info(path: &Path) -> Option<FontInfo> {
    read_font_infos(path).into_iter().next()
}

/// Reads one [`FontInfo`] per face from a font file, supporting TrueType
/// Collections (`.ttc`) as well as single-face fonts.
pub fn read_font_infos(path: &Path) -> Vec<FontInfo> {
    let Ok(data) = std::fs::read(path) else {
        return Vec::new();
    };
    let count = crate::font_tables::fonts_in_collection(&data);
    let mut infos = Vec::new();
    for index in 0..count {
        let Ok(face) = ttf_parser::Face::parse(&data, index) else {
            continue;
        };
        if face.tables().name.is_none() {
            continue;
        }
        let names = extract_names(&face);
        let family = name_id(&face, 1);
        let weight = extract_weight(&face);
        let style_suffix = extract_style_suffix(&face);
        infos.push(FontInfo {
            names,
            family,
            weight,
            style_suffix,
        });
    }
    infos
}

/// Scans font directories and builds a family-name → file-path index,
/// mirroring Ruby `Arrolio::FontScanner`.
#[derive(Debug, Clone)]
pub struct FontScanner {
    directories: Vec<PathBuf>,
    index: Option<HashMap<String, String>>,
}

impl Default for FontScanner {
    fn default() -> Self {
        Self::with_default_directories()
    }
}

impl FontScanner {
    pub fn new(directories: Vec<PathBuf>) -> Self {
        Self {
            directories,
            index: None,
        }
    }

    pub fn with_default_directories() -> Self {
        Self::new(default_directories())
    }

    pub fn directories(&self) -> &[PathBuf] {
        &self.directories
    }

    pub fn index(&self) -> Option<&HashMap<String, String>> {
        self.index.as_ref()
    }

    /// Resolves a font family name, building the index lazily.
    pub fn resolve(&mut self, font_name: &str) -> Option<String> {
        if self.index.is_none() {
            self.build_index();
        }
        self.index
            .as_ref()
            .and_then(|index| index.get(font_name).cloned())
    }

    /// Scans every configured directory recursively for `*.ttf` then
    /// `*.TTF` files and rebuilds the index (first path wins).
    pub fn build_index(&mut self) -> &HashMap<String, String> {
        let mut index = HashMap::new();
        let mut regular_keys = HashSet::new();
        for directory in &self.directories {
            scan_directory(directory, &mut index, &mut regular_keys);
        }
        self.index = Some(index);
        match &self.index {
            Some(index) => index,
            None => unreachable!(),
        }
    }
}

fn scan_directory(
    directory: &Path,
    index: &mut HashMap<String, String>,
    regular_keys: &mut HashSet<String>,
) {
    let mut files = Vec::new();
    collect_files(directory, &mut files);
    files.sort();
    for extension in ["ttf", "TTF", "ttc", "TTC"] {
        for path in &files {
            if path.extension().and_then(OsStr::to_str) == Some(extension) {
                add_to_index(path, index, regular_keys);
            }
        }
    }
}

fn collect_files(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    paths.sort();
    for path in paths {
        let hidden = path
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.starts_with('.'));
        if hidden {
            continue;
        }
        if path.is_dir() {
            collect_files(&path, files);
        } else if path.is_file() {
            files.push(path);
        }
    }
}

fn add_to_index(
    path: &Path,
    index: &mut HashMap<String, String>,
    regular_keys: &mut HashSet<String>,
) {
    let infos = read_font_infos(path);
    if infos.is_empty() {
        return;
    }
    let path_text = path.to_string_lossy().into_owned();
    for info in infos {
        // A regular-weight upright face owns its family-name keys. Styled files
        // (Bold/Italic) are encountered alphabetically first for several
        // families ("Arial Bold.ttf" < "Arial.ttf"), so without this preference
        // the family lookup would embed the Bold face for regular text.
        let is_regular = info.style_suffix.is_none() && info.weight.unwrap_or(400) < 600;
        let mut insert = |index: &mut HashMap<String, String>, key: String| {
            if is_regular {
                if regular_keys.insert(key.clone()) {
                    index.insert(key, path_text.clone());
                }
            } else {
                index.entry(key).or_insert_with(|| path_text.clone());
            }
        };
        for name in info.names {
            insert(index, name);
        }
        if let (Some(family), Some(style_suffix)) =
            (info.family.as_ref(), info.style_suffix.as_ref())
        {
            insert(index, format!("{family} {style_suffix}"));
        }
        if let Some(family) = info.family {
            insert(index, family);
        }
    }
}

fn extract_names(face: &ttf_parser::Face<'_>) -> Vec<String> {
    let mut names = Vec::new();
    for id in [1u16, 4, 6, 16] {
        if let Some(name) = name_id(face, id) {
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    let family = name_id(face, 1);
    let subfamily = name_id(face, 2);
    if let (Some(family), Some(subfamily)) = (family, subfamily) {
        if subfamily == "Regular" {
            names.push(family);
        } else {
            names.push(format!("{family} {subfamily}"));
        }
    }
    let mut unique = Vec::with_capacity(names.len());
    for name in names {
        if !unique.contains(&name) {
            unique.push(name);
        }
    }
    unique
}

fn extract_weight(face: &ttf_parser::Face<'_>) -> Option<u16> {
    let os2 = face
        .raw_face()
        .table(ttf_parser::Tag::from_bytes(b"OS/2"))?;
    let bytes = os2.get(4..6)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn extract_style_suffix(face: &ttf_parser::Face<'_>) -> Option<String> {
    let os2 = face
        .raw_face()
        .table(ttf_parser::Tag::from_bytes(b"OS/2"))?;
    let flags = os2
        .get(62..64)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .unwrap_or(0);
    let weight = os2
        .get(4..6)
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .unwrap_or(0);
    let mut parts = Vec::new();
    if flags & 32 != 0 || weight >= 700 {
        parts.push("Bold");
    }
    if flags & 1 != 0 {
        parts.push("Italic");
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

fn name_id(face: &ttf_parser::Face<'_>, id: u16) -> Option<String> {
    face.names()
        .into_iter()
        .find(|name| name.name_id == id && name.platform_id == PlatformId::Windows)
        .map(|name| strip_name(&decode_utf16be_lossy(name.name)))
}

fn decode_utf16be_lossy(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_be_bytes(*pair))
        .collect();
    let mut text = String::from_utf16_lossy(&units);
    if bytes.len() % 2 == 1 {
        text.push('\u{FFFD}');
    }
    text
}

fn strip_name(text: &str) -> String {
    text.trim_matches(|character: char| character == '\0' || character.is_ascii_whitespace())
        .to_string()
}
