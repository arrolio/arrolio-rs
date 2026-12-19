//! Open registries: annotation kinds (CHAM 21-kind model, 20 built-ins pinned
//! from cham-js `AnnotationKindRegistry`). Kinds are data; unknown kinds
//! round-trip unchanged.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const ANNOTATION_KINDS_JSON: &str = include_str!("../data/annotation-kinds.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationKindSpec {
    pub display_order: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_lane: Option<String>,
    #[serde(default)]
    pub required_params: Vec<String>,
    #[serde(default)]
    pub optional_params: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationKindRegistry {
    pub registry: String,
    pub version: String,
    #[serde(default)]
    pub source: Option<String>,
    pub kinds: BTreeMap<String, AnnotationKindSpec>,
}

impl AnnotationKindRegistry {
    pub fn builtin() -> &'static Self {
        static REGISTRY: OnceLock<AnnotationKindRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            serde_json::from_str(ANNOTATION_KINDS_JSON)
                .expect("embedded annotation-kinds.json is valid")
        })
    }

    pub fn is_known(&self, kind: &str) -> bool {
        self.kinds.contains_key(kind)
    }

    pub fn spec(&self, kind: &str) -> Option<&AnnotationKindSpec> {
        self.kinds.get(kind)
    }

    pub fn kinds(&self) -> impl Iterator<Item = (&String, &AnnotationKindSpec)> {
        self.kinds.iter()
    }

    /// Unknown kinds sort last (99), mirroring cham-js.
    pub fn display_order(&self, kind: &str) -> u32 {
        self.spec(kind).map(|s| s.display_order).unwrap_or(99)
    }
}
