//! Flavor manifests and registry mirroring Ruby `Arrolio::Flavor::Manifest`
//! and `Arrolio::Flavor::Registry`.
//!
//! A flavor is an external directory containing `manifest.yml` plus its
//! generated configuration files (`layout_spec.yml`, `adapter_rules.yml`,
//! `flow_rules.yml`). The manifest declares the flavor's identity and
//! validates its config-file references at load time so broken flavors fail
//! with a typed error.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::error::{ModelError, Result};

/// Manifest fields required by the flavor contract (Ruby
/// `Manifest::REQUIRED_FIELDS`).
pub const REQUIRED_FIELDS: [&str; 3] = ["name", "version", "config_files"];

/// Manifest config roles validated for existence (Ruby
/// `validate_config_files!`).
pub const CONFIG_ROLES: [&str; 3] = ["layout_spec", "adapter_rules", "flow_rules"];

/// Typed view over a flavor's `manifest.yml`.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub path: PathBuf,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    /// Free-form upstream block (Ruby defaults to `{}`).
    pub upstream: Value,
    pub doctypes: Vec<String>,
    pub required_fonts: Vec<String>,
    pub optional_fonts: Vec<String>,
    pub config_files: BTreeMap<String, String>,
}

impl Manifest {
    /// Loads and validates `<flavor_dir>/manifest.yml` (Ruby
    /// `Manifest.load`).
    pub fn load(flavor_dir: impl AsRef<Path>) -> Result<Self> {
        let flavor_dir = flavor_dir.as_ref();
        let manifest_path = flavor_dir.join("manifest.yml");
        if !manifest_path.exists() {
            return Err(flavor_error(
                format!("manifest.yml not found in {}", flavor_dir.display()),
                Some(flavor_dir),
                Some(&manifest_path),
                Vec::new(),
                None,
            ));
        }

        let source = std::fs::read_to_string(&manifest_path).map_err(|error| {
            flavor_error(
                format!(
                    "could not read manifest at {}: {error}",
                    manifest_path.display()
                ),
                Some(flavor_dir),
                Some(&manifest_path),
                Vec::new(),
                None,
            )
        })?;
        let data = crate::style::parse_yaml(&source).map_err(|error| {
            flavor_error(
                format!(
                    "manifest.yml at {} could not be parsed: {error}",
                    manifest_path.display()
                ),
                Some(flavor_dir),
                Some(&manifest_path),
                Vec::new(),
                None,
            )
        })?;
        let Some(map) = data.as_object() else {
            return Err(flavor_error(
                format!(
                    "manifest.yml at {} is not a YAML mapping",
                    manifest_path.display()
                ),
                Some(flavor_dir),
                Some(&manifest_path),
                Vec::new(),
                None,
            ));
        };

        let missing: Vec<String> = REQUIRED_FIELDS
            .iter()
            .filter(|field| !map.contains_key(**field))
            .map(|field| (*field).to_string())
            .collect();
        if !missing.is_empty() {
            return Err(flavor_error(
                format!(
                    "manifest at {} is missing required fields: {missing:?}",
                    manifest_path.display()
                ),
                Some(flavor_dir),
                Some(&manifest_path),
                missing,
                None,
            ));
        }

        if let Some(Value::Object(config_files)) = map.get("config_files") {
            for role in CONFIG_ROLES {
                let Some(value) = config_files.get(role) else {
                    continue;
                };
                if value.is_null() || matches!(value, Value::Bool(false)) {
                    continue;
                }
                let filename = scalar_to_string(value);
                if !flavor_dir.join(&filename).exists() {
                    return Err(flavor_error(
                        format!(
                            "manifest at {} references {role}={filename}, but the file does not exist",
                            manifest_path.display()
                        ),
                        Some(flavor_dir),
                        Some(&manifest_path),
                        Vec::new(),
                        Some(role),
                    ));
                }
            }
        }

        let upstream = match map.get("upstream") {
            Some(value) if !value.is_null() && !matches!(value, Value::Bool(false)) => {
                value.clone()
            }
            _ => Value::Object(Map::new()),
        };
        let fonts = map.get("fonts").and_then(Value::as_object);
        let config_files = map
            .get("config_files")
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|(_, value)| !value.is_null() && !matches!(value, Value::Bool(false)))
                    .map(|(role, value)| (role.clone(), scalar_to_string(value)))
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self {
            path: manifest_path,
            name: map.get("name").map(scalar_to_string).unwrap_or_default(),
            version: map.get("version").map(scalar_to_string).unwrap_or_default(),
            description: match map.get("description") {
                None | Some(Value::Null) => None,
                Some(value) => Some(scalar_to_string(value)),
            },
            upstream,
            doctypes: string_list(map.get("doctypes")),
            required_fonts: string_list(fonts.and_then(|fonts| fonts.get("required"))),
            optional_fonts: string_list(fonts.and_then(|fonts| fonts.get("optional"))),
            config_files,
        })
    }

    /// Resolves a config role to a path under `flavor_dir` (Ruby
    /// `config_path_for(role, flavor_dir)`). Returns `None` for unknown
    /// roles.
    pub fn config_path_for(&self, role: &str, flavor_dir: impl AsRef<Path>) -> Option<PathBuf> {
        self.config_files
            .get(role)
            .map(|file| flavor_dir.as_ref().join(file))
    }

    /// Resolves a config role relative to the manifest's own directory
    /// (the default `flavor_dir` in Ruby).
    pub fn config_path_for_role(&self, role: &str) -> Option<PathBuf> {
        let flavor_dir = self.path.parent().unwrap_or_else(|| Path::new(""));
        self.config_path_for(role, flavor_dir)
    }
}

/// Ruby `Manifest#==` compares path, name, version, description, doctypes,
/// fonts and config files (not upstream).
impl PartialEq for Manifest {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.name == other.name
            && self.version == other.version
            && self.description == other.description
            && self.doctypes == other.doctypes
            && self.required_fonts == other.required_fonts
            && self.optional_fonts == other.optional_fonts
            && self.config_files == other.config_files
    }
}

impl Eq for Manifest {}

/// Ruby `Manifest#hash` hashes class, path, name, version and config files.
impl Hash for Manifest {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.hash(state);
        self.name.hash(state);
        self.version.hash(state);
        for (role, file) in &self.config_files {
            role.hash(state);
            file.hash(state);
        }
    }
}

/// Flavor pipeline registry (Ruby `Arrolio::Flavor::Registry`).
///
/// Ruby stores pipeline classes in a process-global hash; the Rust port uses
/// an explicit registry instance so tests remain isolated and state never
/// leaks between cases. Ruby's `.for` lookup is spelled [`Registry::lookup`]
/// because `for` is a Rust keyword.
#[derive(Debug, Clone)]
pub struct Registry<T = String> {
    flavors: BTreeMap<String, T>,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            flavors: BTreeMap::new(),
        }
    }
}

impl<T> Registry<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a flavor pipeline by name (Ruby `Registry.register`).
    pub fn register(&mut self, name: impl Into<String>, pipeline: T) {
        self.flavors.insert(name.into(), pipeline);
    }

    /// Looks up a registered flavor pipeline (Ruby `Registry.for`). Unknown
    /// names return an error listing the unknown name and registered names.
    pub fn lookup(&self, name: &str) -> Result<&T> {
        self.flavors.get(name).ok_or_else(|| {
            let registered = self
                .names()
                .iter()
                .map(|registered| format!(":{registered}"))
                .collect::<Vec<_>>()
                .join(", ");
            ModelError::Validation(format!(
                "Unknown flavor :{name}; registered: [{registered}]"
            ))
        })
    }

    /// All registered flavor names (sorted; Ruby's hash preserves insertion
    /// order).
    pub fn names(&self) -> Vec<&str> {
        self.flavors.keys().map(String::as_str).collect()
    }

    /// Is a flavor registered? (Ruby `Registry.registered?`).
    pub fn registered(&self, name: &str) -> bool {
        self.flavors.contains_key(name)
    }

    /// Clears all registrations (Ruby `Registry.reset!`).
    pub fn reset(&mut self) {
        self.flavors.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.flavors.is_empty()
    }
}

fn flavor_error(
    message: String,
    flavor_dir: Option<&Path>,
    manifest_path: Option<&Path>,
    missing_fields: Vec<String>,
    missing_role: Option<&str>,
) -> ModelError {
    ModelError::Flavor {
        message,
        flavor_dir: flavor_dir.map(|path| path.display().to_string()),
        manifest_path: manifest_path.map(|path| path.display().to_string()),
        missing_fields,
        missing_role: missing_role.map(str::to_string),
    }
}

fn scalar_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().map(scalar_to_string).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![scalar_to_string(other)],
    }
}
