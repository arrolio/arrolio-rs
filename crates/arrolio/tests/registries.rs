use std::fs;
use std::path::PathBuf;

use serde_json::Value;

use arrolio::layoutspec::{LaneKind, LaneOrientation};
use arrolio::registry::{
    AnnotationKindRegistry, AnnotationKindSpec, BoxRoleRegistry, HandlerRegistry, LaneKindSpec,
    LaneRegistry, LayoutHandler, LayoutHandlerRegistry,
};

fn schemas_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

#[test]
fn annotation_kind_registry_pins_cham_kinds_and_matches_schema_copy() {
    let registry = AnnotationKindRegistry::builtin();
    assert_eq!(registry.kinds().count(), 20);
    let schema: Value = serde_json::from_str(
        &fs::read_to_string(schemas_dir().join("annotation-kinds.json"))
            .expect("schemas/annotation-kinds.json readable"),
    )
    .expect("schemas/annotation-kinds.json is valid JSON");
    let schema_kinds = schema
        .get("kinds")
        .and_then(Value::as_object)
        .expect("schema kinds object");
    assert_eq!(schema_kinds.len(), registry.kinds().count());
    for (kind, spec) in registry.kinds() {
        let schema_spec = schema_kinds
            .get(kind)
            .unwrap_or_else(|| panic!("schema missing kind {kind}"));
        let order = schema_spec
            .get("display_order")
            .and_then(Value::as_u64)
            .expect("schema display_order") as u32;
        assert_eq!(order, spec.display_order, "display_order for {kind}");
        assert_eq!(
            schema_spec.get("suggested_lane").and_then(Value::as_str),
            spec.suggested_lane.as_deref(),
            "suggested_lane for {kind}"
        );
    }
    for kind in [
        "pron",
        "pinyin",
        "bpmf",
        "jyutping",
        "fanqie",
        "zhiyin",
        "tone",
        "meaning",
        "person",
        "place",
        "event",
        "date",
        "allusion",
        "commentary",
        "translation",
        "collation",
        "variant",
        "skqs-variant",
        "see-also",
        "speaker",
    ] {
        assert!(registry.is_known(kind), "missing kind {kind}");
        assert!(registry.spec(kind).is_some());
    }
    assert_eq!(registry.suggested_lane("pron"), Some("over"));
    assert_eq!(registry.suggested_lane("translation"), Some("inline_after"));
    assert_eq!(registry.suggested_lane("not-a-kind"), None);
}

#[test]
fn lane_registry_looks_up_names_and_resolves_annotation_kinds() {
    let registry = LaneRegistry::builtin();
    assert_eq!(registry.len(), 9);
    assert!(!registry.is_empty());
    let expected = [
        ("over", LaneKind::Over),
        ("under", LaneKind::Under),
        ("inline_after", LaneKind::InlineAfter),
        ("margin", LaneKind::Margin),
        ("marks", LaneKind::Marks),
        ("interlinear", LaneKind::Interlinear),
        ("marker", LaneKind::Marker),
        ("side-line", LaneKind::SideLine),
        ("annotation", LaneKind::Annotation),
    ];
    for (name, kind) in expected {
        assert!(registry.is_known(name), "lane {name} missing");
        assert_eq!(registry.kind(name), Some(kind));
        assert_eq!(registry.spec(name).expect("lane spec").kind, Some(kind));
    }
    assert!(!registry.is_known("nope"));
    assert_eq!(registry.kind("nope"), None);
    assert_eq!(registry.spec("nope"), None);

    let side_line = registry.spec("side-line").expect("side-line lane");
    assert!(side_line.is_side_line);
    assert!(!side_line.is_annotation);
    assert!(!registry.spec("over").expect("over lane").is_side_line);
    assert!(
        registry
            .spec("annotation")
            .expect("annotation lane")
            .is_annotation
    );
    assert_eq!(
        registry
            .spec("over")
            .expect("over lane")
            .default_orientation,
        LaneOrientation::Auto
    );

    // Every built-in annotation kind resolves through its suggested lane.
    for (kind, lane) in [
        ("pron", LaneKind::Over),
        ("pinyin", LaneKind::Over),
        ("bpmf", LaneKind::Over),
        ("jyutping", LaneKind::Over),
        ("fanqie", LaneKind::Over),
        ("zhiyin", LaneKind::Over),
        ("tone", LaneKind::Over),
        ("meaning", LaneKind::Annotation),
        ("person", LaneKind::Annotation),
        ("place", LaneKind::Annotation),
        ("event", LaneKind::Annotation),
        ("date", LaneKind::Annotation),
        ("allusion", LaneKind::Annotation),
        ("commentary", LaneKind::Annotation),
        ("translation", LaneKind::InlineAfter),
        ("collation", LaneKind::Interlinear),
        ("variant", LaneKind::Interlinear),
        ("skqs-variant", LaneKind::Margin),
        ("see-also", LaneKind::Marker),
        ("speaker", LaneKind::InlineAfter),
    ] {
        assert_eq!(
            registry.for_annotation_kind(kind),
            Some(lane),
            "annotation kind {kind}"
        );
    }
    // Unknown kinds stay open: no error, just no resolution.
    assert_eq!(registry.for_annotation_kind("unknown-kind"), None);
}

#[test]
fn lane_registry_accepts_extra_lanes_and_custom_annotation_kinds() {
    let mut lanes = LaneRegistry::builtin().clone();
    let alias = LaneKindSpec::for_kind(LaneKind::Over, LaneOrientation::Auto, "Above the span.");
    lanes.register("above", alias);
    assert!(lanes.is_known("above"));
    assert_eq!(lanes.kind("above"), Some(LaneKind::Over));

    let custom = LaneKindSpec::custom(LaneOrientation::Upright, "Custom callout lane.");
    lanes.register("callout", custom);
    assert_eq!(lanes.len(), 11);
    assert!(lanes.is_known("callout"));
    assert_eq!(lanes.kind("callout"), None);
    assert!(lanes.spec("callout").is_some());

    let mut kinds = AnnotationKindRegistry::builtin().clone();
    kinds.register(
        "soapbox",
        AnnotationKindSpec {
            display_order: 13,
            output_kind: None,
            family: Some("custom".to_string()),
            suggested_lane: Some("callout".to_string()),
            required_params: Vec::new(),
            optional_params: Vec::new(),
        },
    );
    // Custom lane without a typed LaneKind does not resolve to a LaneKind.
    assert_eq!(lanes.for_annotation_kind_with(&kinds, "soapbox"), None);
    // A custom kind suggesting a typed lane resolves.
    kinds.register(
        "aside",
        AnnotationKindSpec {
            display_order: 14,
            output_kind: None,
            family: Some("custom".to_string()),
            suggested_lane: Some("side-line".to_string()),
            required_params: Vec::new(),
            optional_params: Vec::new(),
        },
    );
    assert_eq!(
        lanes.for_annotation_kind_with(&kinds, "aside"),
        Some(LaneKind::SideLine)
    );
    assert_eq!(lanes.for_annotation_kind("pron"), Some(LaneKind::Over));
}

#[test]
fn box_role_registry_maps_roles_to_pdf_structure_types() {
    let registry = BoxRoleRegistry::builtin();
    let expected = [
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
    for (role, structure_type) in expected {
        assert!(registry.is_known(role), "role {role} missing");
        assert_eq!(registry.structure_type(role), structure_type);
    }
    // Standard type names are accepted case-insensitively, like the old table.
    assert_eq!(registry.structure_type("P"), "P");
    assert_eq!(registry.structure_type("h1"), "H1");
    assert_eq!(registry.structure_type("TR"), "TR");
    assert_eq!(registry.structure_type("blockquote"), "BlockQuote");
    assert_eq!(registry.structure_type(" table_row "), "TR");
    // Unknown and blank roles fall back to P.
    assert_eq!(registry.structure_type("unknown"), "P");
    assert_eq!(registry.structure_type(""), "P");
    assert_eq!(registry.structure_type("   "), "P");
    assert!(!registry.is_known("unknown"));
    assert!(!registry.is_known(""));
    assert_eq!(registry.roles().count(), expected.len());
}

#[test]
fn box_role_registry_extends_without_engine_code() {
    let mut registry = BoxRoleRegistry::builtin().clone();
    assert_eq!(registry.structure_type("callout"), "P");
    registry.register("callout", "Aside");
    assert!(registry.is_known("callout"));
    assert_eq!(registry.structure_type("callout"), "Aside");
    assert_eq!(registry.structure_type("ASIDE"), "Aside");
    assert_eq!(
        registry.roles().find(|(role, _)| *role == "callout"),
        Some(("callout", "Aside"))
    );
}

#[test]
fn handler_registry_dispatches_and_supports_ocp_extension() {
    let mut registry: HandlerRegistry<fn(&str) -> String> = HandlerRegistry::new();
    assert!(registry.is_empty());
    registry.register("paragraph", |text: &str| format!("<p>{text}</p>"));

    // OCP acceptance: a new kind is a registry entry + a handler; no engine
    // code changes and dispatch goes through the registry.
    registry.register("callout", |text: &str| format!("<aside>{text}</aside>"));
    assert_eq!(registry.len(), 2);
    assert_eq!(
        registry.names().collect::<Vec<_>>(),
        vec!["callout", "paragraph"]
    );
    let dispatch = |kind: &str, text: &str| -> String {
        registry
            .get(kind)
            .unwrap_or_else(|| panic!("no handler registered for {kind}"))(text)
    };
    assert_eq!(dispatch("paragraph", "body"), "<p>body</p>");
    assert_eq!(dispatch("callout", "note"), "<aside>note</aside>");
    assert!(registry.get("missing").is_none());
}

#[test]
fn layout_handler_registry_maps_box_kinds_and_extends_at_runtime() {
    let registry = LayoutHandlerRegistry::builtin();
    assert_eq!(registry.len(), 10);
    for (kind, box_type) in [
        ("text_block", "text_block"),
        ("line", "line"),
        ("text_run", "text_run"),
        ("inline_box", "inline_box"),
        ("path_run", "path_run"),
        ("image_run", "image_run"),
        ("image", "image"),
        ("path", "path"),
        ("table", "table"),
        ("group", "group"),
    ] {
        assert!(registry.is_known(kind), "handler {kind} missing");
        assert_eq!(registry.get(kind).expect("handler").box_type, box_type);
    }
    assert_eq!(
        registry
            .get("image")
            .expect("image handler")
            .default_role
            .as_deref(),
        Some("Figure")
    );

    let mut extended = registry.clone();
    extended.register(
        "callout",
        LayoutHandler::new("group", Some("Aside"), "Custom callout box."),
    );
    let handler = extended.get("callout").expect("registered callout handler");
    assert_eq!(handler.box_type, "group");
    assert_eq!(handler.default_role.as_deref(), Some("Aside"));
    assert_eq!(extended.len(), 11);
    assert_eq!(registry.get("callout"), None);
}
