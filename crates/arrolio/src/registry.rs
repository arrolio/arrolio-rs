//! Open registries: annotation kinds (CHAM 21-kind model, 20 built-ins pinned
//! from cham-js `AnnotationKindRegistry`), annotation lanes, box roles
//! (PSM role → PDF structure type), and layout handlers (kind → handler).
//! Kinds are data; unknown kinds round-trip unchanged. A new kind is a
//! registry entry + handler, never an engine edit (OCP).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::layoutspec::{LaneKind, LaneOrientation};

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

    /// Suggested lane name for an annotation kind (`None` for unknown kinds
    /// and kinds without a suggestion).
    pub fn suggested_lane(&self, kind: &str) -> Option<&str> {
        self.spec(kind)
            .and_then(|spec| spec.suggested_lane.as_deref())
    }

    /// Register (or replace) a kind spec, extending the open registry without
    /// touching the engine.
    pub fn register(&mut self, kind: impl Into<String>, spec: AnnotationKindSpec) {
        self.kinds.insert(kind.into(), spec);
    }
}

/// Static descriptor for one annotation lane name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneKindSpec {
    /// Typed lane kind. `None` for custom lanes registered beyond the
    /// built-in [`LaneKind`] vocabulary.
    pub kind: Option<LaneKind>,
    /// Orientation used when a LayoutSpec `LaneSpec` omits `orientation`.
    pub default_orientation: LaneOrientation,
    /// True for the `side-line` lane (專名號 / 書名號 lines beside names).
    pub is_side_line: bool,
    /// True for the `annotation` body-stream lane.
    pub is_annotation: bool,
    pub description: String,
}

impl LaneKindSpec {
    /// Spec for a built-in typed lane kind.
    pub fn for_kind(
        kind: LaneKind,
        default_orientation: LaneOrientation,
        description: impl Into<String>,
    ) -> Self {
        Self {
            kind: Some(kind),
            default_orientation,
            is_side_line: false,
            is_annotation: false,
            description: description.into(),
        }
    }

    /// Spec for a custom lane name with no built-in [`LaneKind`].
    pub fn custom(default_orientation: LaneOrientation, description: impl Into<String>) -> Self {
        Self {
            kind: None,
            default_orientation,
            is_side_line: false,
            is_annotation: false,
            description: description.into(),
        }
    }

    /// Mark this lane as a side-line lane.
    pub fn with_side_line(mut self) -> Self {
        self.is_side_line = true;
        self
    }

    /// Mark this lane as the annotation body-stream lane.
    pub fn with_annotation(mut self) -> Self {
        self.is_annotation = true;
        self
    }
}

/// Open registry of annotation lane names → lane specs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneRegistry {
    lanes: BTreeMap<String, LaneKindSpec>,
}

impl Default for LaneRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LaneRegistry {
    /// Empty registry.
    pub fn new() -> Self {
        Self {
            lanes: BTreeMap::new(),
        }
    }

    /// The nine built-in lanes from the layout language (design 02/09).
    pub fn builtin() -> &'static Self {
        static REGISTRY: OnceLock<LaneRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let mut registry = Self::new();
            let _ = registry.register(
                "over",
                LaneKindSpec::for_kind(
                    LaneKind::Over,
                    LaneOrientation::Auto,
                    "Above the base span (ruby / furigana / pinyin / bopomofo); beside the base in vertical writing.",
                ),
            );
            let _ = registry.register(
                "under",
                LaneKindSpec::for_kind(
                    LaneKind::Under,
                    LaneOrientation::Auto,
                    "Below the base span.",
                ),
            );
            let _ = registry.register(
                "inline_after",
                LaneKindSpec::for_kind(
                    LaneKind::InlineAfter,
                    LaneOrientation::Upright,
                    "Inline note continuing immediately after the base span (雙行小注 / 夾注).",
                ),
            );
            let _ = registry.register(
                "margin",
                LaneKindSpec::for_kind(
                    LaneKind::Margin,
                    LaneOrientation::Upright,
                    "Page-margin lane with leader/anchor and collision stacking (眉批 / 旁批).",
                ),
            );
            let _ = registry.register(
                "marks",
                LaneKindSpec::for_kind(
                    LaneKind::Marks,
                    LaneOrientation::Upright,
                    "Per-glyph side marks lane (圈點 / 評點 / 著重號 / 句讀).",
                ),
            );
            let _ = registry.register(
                "interlinear",
                LaneKindSpec::for_kind(
                    LaneKind::Interlinear,
                    LaneOrientation::Upright,
                    "Interlinear variant lane aligned under the column (校勘).",
                ),
            );
            let _ = registry.register(
                "marker",
                LaneKindSpec::for_kind(
                    LaneKind::Marker,
                    LaneOrientation::Auto,
                    "Numbered annotation marker {N} at the range start.",
                ),
            );
            let _ = registry.register(
                "side-line",
                LaneKindSpec::for_kind(
                    LaneKind::SideLine,
                    LaneOrientation::Auto,
                    "Line along a name: vertical left, horizontal under (專名號 / 書名號).",
                )
                .with_side_line(),
            );
            let _ = registry.register(
                "annotation",
                LaneKindSpec::for_kind(
                    LaneKind::Annotation,
                    LaneOrientation::Upright,
                    "Page-bottom/margin annotation body stream, like footnotes.",
                )
                .with_annotation(),
            );
            registry
        })
    }

    /// Register (or replace) a lane name → spec; returns the previous spec.
    pub fn register(
        &mut self,
        name: impl Into<String>,
        spec: LaneKindSpec,
    ) -> Option<LaneKindSpec> {
        self.lanes.insert(name.into(), spec)
    }

    pub fn is_known(&self, name: &str) -> bool {
        self.lanes.contains_key(name)
    }

    pub fn spec(&self, name: &str) -> Option<&LaneKindSpec> {
        self.lanes.get(name)
    }

    /// Typed lane kind for a registered name (`None` for unknown names and
    /// for custom lanes without a built-in [`LaneKind`]).
    pub fn kind(&self, name: &str) -> Option<LaneKind> {
        self.spec(name).and_then(|spec| spec.kind)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.lanes.keys().map(String::as_str)
    }

    pub fn lanes(&self) -> impl Iterator<Item = (&str, &LaneKindSpec)> {
        self.lanes.iter().map(|(name, spec)| (name.as_str(), spec))
    }

    pub fn len(&self) -> usize {
        self.lanes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }

    /// Cross-registry resolution: annotation kind → lane kind, using the
    /// built-in annotation kind registry. Unknown annotation kinds, kinds
    /// without a suggested lane, and unregistered lane names yield `None`
    /// (no error).
    pub fn for_annotation_kind(&self, kind: &str) -> Option<LaneKind> {
        self.for_annotation_kind_with(AnnotationKindRegistry::builtin(), kind)
    }

    /// Cross-registry resolution against a specific annotation kind registry
    /// (for custom/extended kind sets).
    pub fn for_annotation_kind_with(
        &self,
        annotation_kinds: &AnnotationKindRegistry,
        kind: &str,
    ) -> Option<LaneKind> {
        let lane_name = annotation_kinds.suggested_lane(kind)?;
        self.kind(lane_name)
    }
}

/// Standard PDF structure-type table from PDF 1.7 Table 10.20 keyed by PSM
/// role (or by the standard type name itself, matched case-insensitively).
const BUILTIN_BOX_ROLES: &[(&str, &str)] = &[
    ("document", "Document"),
    ("part", "Part"),
    ("section", "Sect"),
    ("heading", "H"),
    ("heading1", "H1"),
    ("heading2", "H2"),
    ("heading3", "H3"),
    ("heading4", "H4"),
    ("heading5", "H5"),
    ("heading6", "H6"),
    ("paragraph", "P"),
    ("text", "P"),
    ("table", "Table"),
    ("table_row", "TR"),
    ("table_header", "TH"),
    ("table_data", "TD"),
    ("list", "L"),
    ("list_item", "LI"),
    ("figure", "Figure"),
    ("caption", "Caption"),
    ("footnote", "Footnote"),
    ("link", "Link"),
    ("quote", "BlockQuote"),
    ("code", "Code"),
    ("annotation", "Note"),
];

/// Open registry mapping PSM roles / marked-content tags to standard PDF
/// structure types. The built-in table is the authority the PDF document
/// assembler consults for `/StructElem /S`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxRoleRegistry {
    roles: BTreeMap<String, String>,
}

impl Default for BoxRoleRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl BoxRoleRegistry {
    /// Empty registry: every lookup falls back to `P`.
    pub fn new() -> Self {
        Self {
            roles: BTreeMap::new(),
        }
    }

    /// Built-in PSM role → PDF structure type table.
    pub fn builtin() -> &'static Self {
        static REGISTRY: OnceLock<BoxRoleRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let mut registry = Self::new();
            for (role, structure_type) in BUILTIN_BOX_ROLES {
                registry.register(*role, *structure_type);
            }
            registry
        })
    }

    /// Register (or replace) a role → structure type mapping.
    pub fn register(&mut self, role: impl Into<String>, structure_type: impl Into<String>) {
        self.roles.insert(role.into(), structure_type.into());
    }

    fn lookup(&self, role: &str) -> Option<&str> {
        let trimmed = role.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        self.roles.iter().find_map(|(candidate, standard)| {
            (lower == candidate.to_ascii_lowercase() || lower == standard.to_ascii_lowercase())
                .then_some(standard.as_str())
        })
    }

    /// Standard PDF structure type for a role or standard type name (matched
    /// trimmed and case-insensitively). Unknown roles fall back to `P`,
    /// matching Ruby's `STRUCT_TYPES.fetch(type, :P)`.
    pub fn structure_type(&self, role: &str) -> String {
        self.lookup(role).unwrap_or("P").to_string()
    }

    /// Whether `role` matches a registered role or standard type name.
    pub fn is_known(&self, role: &str) -> bool {
        self.lookup(role).is_some()
    }

    /// Registered roles and their standard structure types, in name order.
    pub fn roles(&self) -> impl Iterator<Item = (&str, &str)> {
        self.roles
            .iter()
            .map(|(role, standard)| (role.as_str(), standard.as_str()))
    }
}

/// Open `kind → handler` registry. Handlers are values of any type `H`
/// (function pointers, closures, descriptors, trait objects); dispatch is a
/// map lookup, so a new kind needs only a `register` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerRegistry<H> {
    handlers: BTreeMap<String, H>,
}

impl<H> Default for HandlerRegistry<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H> HandlerRegistry<H> {
    /// Empty handler registry.
    pub fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
        }
    }

    /// Register (or replace) the handler for `kind`; returns the previous
    /// handler, if any.
    pub fn register(&mut self, kind: impl Into<String>, handler: H) -> Option<H> {
        self.handlers.insert(kind.into(), handler)
    }

    pub fn get(&self, kind: &str) -> Option<&H> {
        self.handlers.get(kind)
    }

    pub fn is_known(&self, kind: &str) -> bool {
        self.handlers.contains_key(kind)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.handlers.keys().map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &H)> {
        self.handlers
            .iter()
            .map(|(kind, handler)| (kind.as_str(), handler))
    }

    pub fn len(&self) -> usize {
        self.handlers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty()
    }
}

/// Handler descriptor for a PSM box kind: the kernel box variant a construct
/// lowers to and the default structure role carried by that box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutHandler {
    /// PSM kernel box variant produced by this handler (`text_block`,
    /// `image`, `path`, `table`, `group`, ...).
    pub box_type: String,
    /// Default PSM structure role for the box, if it carries one.
    pub default_role: Option<String>,
    pub description: String,
}

impl LayoutHandler {
    pub fn new(
        box_type: impl Into<String>,
        default_role: Option<&str>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            box_type: box_type.into(),
            default_role: default_role.map(str::to_owned),
            description: description.into(),
        }
    }
}

/// Open registry mapping PSM box kind names → layout handler descriptors.
/// Built-ins cover the kernel box union; a new construct kind (e.g. a
/// `callout` lowering to a `group`) registers a handler at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LayoutHandlerRegistry {
    handlers: HandlerRegistry<LayoutHandler>,
}

impl LayoutHandlerRegistry {
    /// Empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Built-in handlers for the PSM kernel box kinds.
    pub fn builtin() -> &'static Self {
        static REGISTRY: OnceLock<LayoutHandlerRegistry> = OnceLock::new();
        REGISTRY.get_or_init(|| {
            let mut registry = Self::new();
            for (kind, box_type, default_role, description) in [
                (
                    "text_block",
                    "text_block",
                    Some("P"),
                    "Composes lines into a paragraph or heading block.",
                ),
                ("line", "line", None, "One laid-out line of runs."),
                ("text_run", "text_run", None, "A positioned glyph run."),
                (
                    "inline_box",
                    "inline_box",
                    None,
                    "An inline box with nested children.",
                ),
                ("path_run", "path_run", None, "A vector path inside a line."),
                (
                    "image_run",
                    "image_run",
                    None,
                    "An inline image inside a line.",
                ),
                (
                    "image",
                    "image",
                    Some("Figure"),
                    "A positioned raster/vector image.",
                ),
                ("path", "path", None, "A standalone vector path."),
                (
                    "table",
                    "table",
                    Some("Table"),
                    "A table box with rows and cells.",
                ),
                ("group", "group", None, "A box grouping arbitrary children."),
            ] {
                registry.register(
                    kind,
                    LayoutHandler::new(box_type, default_role, description),
                );
            }
            registry
        })
    }

    pub fn register(
        &mut self,
        kind: impl Into<String>,
        handler: LayoutHandler,
    ) -> Option<LayoutHandler> {
        self.handlers.register(kind, handler)
    }

    pub fn get(&self, kind: &str) -> Option<&LayoutHandler> {
        self.handlers.get(kind)
    }

    pub fn is_known(&self, kind: &str) -> bool {
        self.handlers.is_known(kind)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.handlers.names()
    }

    pub fn len(&self) -> usize {
        self.handlers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_kind_registry_exposes_suggested_lanes_and_extends() {
        let registry = AnnotationKindRegistry::builtin();
        assert_eq!(registry.suggested_lane("pron"), Some("over"));
        assert_eq!(registry.suggested_lane("translation"), Some("inline_after"));
        assert_eq!(registry.suggested_lane("skqs-variant"), Some("margin"));
        assert_eq!(registry.suggested_lane("custom-unknown"), None);

        let mut custom = registry.clone();
        custom.register(
            "callout",
            AnnotationKindSpec {
                display_order: 13,
                output_kind: Some("callout".to_string()),
                family: Some("custom".to_string()),
                suggested_lane: Some("margin".to_string()),
                required_params: Vec::new(),
                optional_params: Vec::new(),
            },
        );
        assert!(custom.is_known("callout"));
        assert_eq!(custom.suggested_lane("callout"), Some("margin"));
        assert_eq!(custom.display_order("callout"), 13);
    }

    #[test]
    fn lane_registry_covers_all_nine_builtin_lanes() {
        let registry = LaneRegistry::builtin();
        assert_eq!(registry.len(), 9);
        assert_eq!(
            registry.names().collect::<Vec<_>>(),
            vec![
                "annotation",
                "inline_after",
                "interlinear",
                "margin",
                "marker",
                "marks",
                "over",
                "side-line",
                "under",
            ]
        );
        for (name, expected) in [
            ("over", LaneKind::Over),
            ("under", LaneKind::Under),
            ("inline_after", LaneKind::InlineAfter),
            ("margin", LaneKind::Margin),
            ("marks", LaneKind::Marks),
            ("interlinear", LaneKind::Interlinear),
            ("marker", LaneKind::Marker),
            ("side-line", LaneKind::SideLine),
            ("annotation", LaneKind::Annotation),
        ] {
            assert!(registry.is_known(name), "missing lane {name}");
            assert_eq!(registry.kind(name), Some(expected));
            assert!(!registry
                .spec(name)
                .expect("lane spec")
                .description
                .is_empty());
        }
        assert!(
            registry
                .spec("side-line")
                .expect("side-line spec")
                .is_side_line
        );
        assert!(
            registry
                .spec("annotation")
                .expect("annotation spec")
                .is_annotation
        );
        assert!(!registry.spec("over").expect("over spec").is_side_line);
        assert_eq!(registry.kind("unknown"), None);
        assert!(!registry.is_known("unknown"));
    }

    #[test]
    fn lane_registry_resolves_annotation_kinds_and_custom_lanes() {
        let registry = LaneRegistry::builtin();
        assert_eq!(registry.for_annotation_kind("pron"), Some(LaneKind::Over));
        assert_eq!(
            registry.for_annotation_kind("translation"),
            Some(LaneKind::InlineAfter)
        );
        assert_eq!(
            registry.for_annotation_kind("collation"),
            Some(LaneKind::Interlinear)
        );
        assert_eq!(
            registry.for_annotation_kind("skqs-variant"),
            Some(LaneKind::Margin)
        );
        assert_eq!(
            registry.for_annotation_kind("see-also"),
            Some(LaneKind::Marker)
        );
        assert_eq!(registry.for_annotation_kind("unknown-kind"), None);

        // A custom lane name can be registered without touching the engine
        // and resolved from a custom annotation kind registry.
        let mut lanes = registry.clone();
        let custom_lane = LaneKindSpec::custom(LaneOrientation::Upright, "Custom callout lane.");
        lanes.register("callout", custom_lane);
        assert!(lanes.is_known("callout"));
        assert_eq!(lanes.kind("callout"), None);
        assert!(!lanes.is_empty());
        assert_eq!(LaneRegistry::new().len(), 0);
        assert!(LaneRegistry::new().is_empty());
    }

    #[test]
    fn box_role_registry_maps_roles_and_standard_names() {
        let registry = BoxRoleRegistry::builtin();
        assert!(registry.is_known("paragraph"));
        assert!(registry.is_known("figure"));
        assert!(registry.is_known("P"));
        assert!(registry.is_known("  H1 "));
        assert!(!registry.is_known("unknown"));
        assert!(!registry.is_known("   "));

        assert_eq!(registry.structure_type("document"), "Document");
        assert_eq!(registry.structure_type("section"), "Sect");
        assert_eq!(registry.structure_type("heading3"), "H3");
        assert_eq!(registry.structure_type("paragraph"), "P");
        assert_eq!(registry.structure_type("table_row"), "TR");
        assert_eq!(registry.structure_type("quote"), "BlockQuote");
        assert_eq!(registry.structure_type("tr"), "TR");
        assert_eq!(registry.structure_type("Unknown"), "P");
        assert_eq!(registry.structure_type(""), "P");
        assert_eq!(registry.structure_type("  "), "P");

        let builtin_roles: BTreeMap<&str, &str> = registry.roles().collect();
        assert_eq!(builtin_roles.len(), BUILTIN_BOX_ROLES.len());
        assert_eq!(builtin_roles.get("table_data"), Some(&"TD"));
    }

    #[test]
    fn box_role_registry_extends_without_engine_edits() {
        let mut registry = BoxRoleRegistry::builtin().clone();
        assert_eq!(registry.structure_type("callout"), "P");
        registry.register("callout", "Aside");
        assert!(registry.is_known("callout"));
        assert_eq!(registry.structure_type("callout"), "Aside");
        assert_eq!(registry.structure_type("CALLOUT"), "Aside");
        assert_eq!(registry.structure_type("aside"), "Aside");
        assert_eq!(registry.roles().count(), BUILTIN_BOX_ROLES.len() + 1);

        let empty = BoxRoleRegistry::new();
        assert_eq!(empty.roles().count(), 0);
        assert_eq!(empty.structure_type("paragraph"), "P");
        assert_eq!(BoxRoleRegistry::default(), empty);
    }

    #[test]
    fn handler_registry_registers_looks_up_and_replaces() {
        let mut registry: HandlerRegistry<fn(&str) -> String> = HandlerRegistry::new();
        assert!(registry.is_empty());
        assert_eq!(registry.len(), 0);
        assert_eq!(registry.get("paragraph"), None);

        registry.register("paragraph", |text: &str| format!("<p>{text}</p>"));
        registry.register("callout", |text: &str| format!("<aside>{text}</aside>"));
        assert_eq!(registry.len(), 2);
        assert!(registry.is_known("callout"));
        assert_eq!(
            registry.names().collect::<Vec<_>>(),
            vec!["callout", "paragraph"]
        );
        let handler = registry.get("callout").expect("callout handler");
        assert_eq!(handler("note"), "<aside>note</aside>");

        let replaced = registry.register("callout", |text: &str| format!("<div>{text}</div>"));
        assert!(replaced.is_some());
        let handler = registry.get("callout").expect("replaced handler");
        assert_eq!(handler("note"), "<div>note</div>");
        assert_eq!(registry.iter().count(), 2);
        assert_eq!(HandlerRegistry::<fn(&str)>::new().len(), 0);
    }

    #[test]
    fn layout_handler_registry_covers_box_kinds_and_extends() {
        let registry = LayoutHandlerRegistry::builtin();
        assert_eq!(registry.len(), 10);
        assert_eq!(
            registry.names().collect::<Vec<_>>(),
            vec![
                "group",
                "image",
                "image_run",
                "inline_box",
                "line",
                "path",
                "path_run",
                "table",
                "text_block",
                "text_run",
            ]
        );
        let text_block = registry.get("text_block").expect("text_block handler");
        assert_eq!(text_block.box_type, "text_block");
        assert_eq!(text_block.default_role.as_deref(), Some("P"));
        assert_eq!(
            registry.get("image").expect("image handler").box_type,
            "image"
        );
        assert_eq!(
            registry
                .get("image")
                .expect("image handler")
                .default_role
                .as_deref(),
            Some("Figure")
        );
        assert_eq!(
            registry.get("table").expect("table handler").box_type,
            "table"
        );
        assert_eq!(
            registry.get("group").expect("group handler").box_type,
            "group"
        );
        assert_eq!(registry.get("unknown"), None);

        let mut custom = registry.clone();
        let handler = LayoutHandler::new("group", Some("Aside"), "Custom callout box.");
        custom.register("callout", handler.clone());
        assert!(custom.is_known("callout"));
        assert_eq!(custom.len(), 11);
        assert_eq!(custom.get("callout"), Some(&handler));
        assert_eq!(LayoutHandlerRegistry::new().len(), 0);
        assert!(LayoutHandlerRegistry::new().is_empty());
    }
}
