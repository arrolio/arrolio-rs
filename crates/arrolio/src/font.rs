//! Font manifest and resolution chain mirroring Ruby
//! `Arrolio::Font::Manifest` and `Arrolio::Font::Resolver`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{ModelError, Result};

pub const STANDARD_14: [&str; 14] = [
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
    "Symbol",
    "ZapfDingbats",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    families: BTreeMap<String, BTreeMap<String, String>>,
    fallback_chain: Vec<String>,
}

impl Manifest {
    pub fn new(
        families: BTreeMap<String, BTreeMap<String, String>>,
        fallback_chain: Vec<String>,
    ) -> Self {
        Self {
            families,
            fallback_chain,
        }
    }

    pub fn families(&self) -> &BTreeMap<String, BTreeMap<String, String>> {
        &self.families
    }

    pub fn fallback_chain(&self) -> &[String] {
        &self.fallback_chain
    }

    /// Resolves a font name + weight + style to a file path, trying the
    /// primary family first and then the fallback chain.
    pub fn resolve(&self, font_name: &str, weight: &str, style: &str) -> Option<String> {
        let variant = variant_key(weight, style);
        if let Some(path) = lookup(self.families.get(font_name), variant) {
            return Some(path.clone());
        }
        self.fallback_chain
            .iter()
            .find_map(|family| lookup(self.families.get(family), variant).cloned())
    }

    /// All `(family, variant, path)` entries flattened to the legacy
    /// `font_paths` map (only paths that exist on disk).
    pub fn to_flat_paths(&self) -> BTreeMap<String, String> {
        let mut result = BTreeMap::new();
        for (family, variants) in &self.families {
            for (variant, path) in variants {
                if path.is_empty() || !Path::new(path).exists() {
                    continue;
                }
                result.insert(variant_name(family, variant), path.clone());
            }
        }
        result
    }

    /// The regular variant path for a family (used by `Resolver`).
    pub fn path_for(&self, family: &str) -> Option<&str> {
        self.families
            .get(family)
            .and_then(|variants| variants.get("regular"))
            .map(String::as_str)
    }

    pub fn required_families(&self) -> Vec<String> {
        self.families.keys().cloned().collect()
    }

    /// Builds a manifest from a JSON/YAML-shaped map: `{ "families": { ... },
    /// "fallback": [ ... ] }`.
    pub fn from_json(value: &serde_json::Value) -> Manifest {
        let mut families = BTreeMap::new();
        if let Some(map) = value.get("families").and_then(|v| v.as_object()) {
            for (family, variants) in map {
                let mut entry = BTreeMap::new();
                if let Some(variants) = variants.as_object() {
                    for (variant, path) in variants {
                        if let Some(path) = path.as_str() {
                            entry.insert(variant.clone(), path.to_string());
                        }
                    }
                }
                families.insert(family.clone(), entry);
            }
        }
        let fallback_chain = value
            .get("fallback")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Manifest::new(families, fallback_chain)
    }
}

fn variant_key(weight: &str, style: &str) -> &'static str {
    let bold = weight.eq_ignore_ascii_case("bold");
    let italic = style.eq_ignore_ascii_case("italic");
    if bold && italic {
        "bold_italic"
    } else if bold {
        "bold"
    } else if italic {
        "italic"
    } else {
        "regular"
    }
}

fn lookup<'a>(
    family_variants: Option<&'a BTreeMap<String, String>>,
    variant: &str,
) -> Option<&'a String> {
    let family_variants = family_variants?;
    family_variants
        .get(variant)
        .or_else(|| family_variants.get("regular"))
}

fn variant_name(family: &str, variant: &str) -> String {
    match variant {
        "regular" => family.to_string(),
        "bold" => format!("{family} Bold"),
        "italic" => format!("{family} Italic"),
        "bold_italic" => format!("{family} BoldItalic"),
        _ => family.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct Resolver {
    manifest: Option<Manifest>,
    font_paths: BTreeMap<String, String>,
    strict: bool,
    resolved: BTreeMap<String, Option<String>>,
    unresolved: Vec<String>,
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new(None, BTreeMap::new(), false)
    }
}

impl Resolver {
    pub fn new(
        manifest: Option<Manifest>,
        font_paths: BTreeMap<String, String>,
        strict: bool,
    ) -> Self {
        Self {
            manifest,
            font_paths,
            strict,
            resolved: BTreeMap::new(),
            unresolved: Vec::new(),
        }
    }

    pub fn standard_14(family_name: &str) -> bool {
        STANDARD_14.contains(&family_name)
    }

    pub fn resolved(&self) -> &BTreeMap<String, Option<String>> {
        &self.resolved
    }

    pub fn unresolved(&self) -> &[String] {
        &self.unresolved
    }

    /// Resolves a single family name. Returns the path (or the standard-14
    /// name) or `None`. Does not raise in strict mode.
    pub fn resolve(&mut self, family_name: &str) -> Option<String> {
        if let Some(existing) = self.resolved.get(family_name) {
            return existing.clone();
        }
        let path = self.lookup(family_name);
        self.resolved.insert(family_name.to_string(), path.clone());
        if path.is_none() && !Self::standard_14(family_name) {
            self.unresolved.push(family_name.to_string());
        }
        path
    }

    /// Resolves every family declared by the manifest or font_paths. In
    /// strict mode returns an error listing every unresolved font.
    pub fn resolve_all(&mut self) -> Result<BTreeMap<String, Option<String>>> {
        for family in self.families_to_resolve() {
            self.resolve(&family);
        }
        if self.strict && !self.unresolved.is_empty() {
            return Err(ModelError::Validation(format!(
                "strict mode: unresolved required fonts: {}",
                self.unresolved.join(", ")
            )));
        }
        Ok(self.resolved.clone())
    }

    fn lookup(&self, family: &str) -> Option<String> {
        if let Some(manifest) = &self.manifest {
            if let Some(path) = manifest.path_for(family) {
                if Path::new(path).exists() {
                    return Some(path.to_string());
                }
            }
        }
        if let Some(path) = self.font_paths.get(family) {
            if Path::new(path).exists() {
                return Some(path.clone());
            }
        }
        if Self::standard_14(family) {
            return Some(family.to_string());
        }
        None
    }

    fn families_to_resolve(&self) -> Vec<String> {
        let mut families = Vec::new();
        if let Some(manifest) = &self.manifest {
            families.extend(manifest.required_families());
        }
        for family in self.font_paths.keys() {
            if !families.contains(family) {
                families.push(family.clone());
            }
        }
        families
    }
}
