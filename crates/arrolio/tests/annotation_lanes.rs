//! Annotation lane placement tests (design 09, arrolio-rs #15).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::json;

use arrolio::annotation_lanes::place_annotations;
use arrolio::common::{Alignment, Direction, Length, Rect};
use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content::{
    Annotation, Block, Content, Inline, Meta, NodeRefTarget, Section, Target, TextInline,
};
use arrolio::content_model::Metadata;
use arrolio::diagnostics::Severity;
use arrolio::engine::layout_flowables_with_context;
use arrolio::facade;
use arrolio::flow_context::FlowContext;
use arrolio::flowables::{
    Flowable, Footnote, FootnoteMarkerFlowable, HeadingFlowable, TextFlowable, TextStyle,
};
use arrolio::layoutspec::{
    Collision, LaneKind, LaneOrientation, LaneSpec, LayoutSpec, Margins, PageMaster, PageSize,
    PageSizeName,
};
use arrolio::psm::{
    Anchor, AnchorKind, AnchorSource, BoxItem, DocumentInfo, LayoutDocument, Orientation,
    PlacedAnnotation, Region, Run, TextBlock,
};
use arrolio::textlayout::ParagraphRun;

fn master() -> PageMaster {
    PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Single(Length::Integer(72)),
        bleed: None,
        regions: BTreeMap::new(),
        columns: None,
        character_grid: None,
        furniture: None,
    }
}

fn style() -> TextStyle {
    TextStyle {
        font_name: "Times-Roman".to_string(),
        font_size: 10.0,
        align: Alignment::Left,
        ..TextStyle::default()
    }
}

fn heading_style() -> TextStyle {
    TextStyle {
        font_name: "Times-Bold".to_string(),
        font_size: 12.0,
        align: Alignment::Left,
        ..TextStyle::default()
    }
}

fn document_info() -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "zh-Hant".to_string(),
        direction: Direction::Ltr,
    }
}

fn layout_spec(lanes: Vec<(&str, LaneSpec)>) -> LayoutSpec {
    let annotation_lanes = lanes
        .into_iter()
        .map(|(kind, spec)| (kind.to_string(), spec))
        .collect();
    LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters: BTreeMap::new(),
        styles: None,
        rules: None,
        streams: None,
        annotation_lanes: Some(annotation_lanes),
        generated: None,
        layers: None,
        hierarchy: None,
        publication: None,
    }
}

fn empty_layout_spec() -> LayoutSpec {
    layout_spec(Vec::new())
}

fn lane(kind: LaneKind) -> LaneSpec {
    LaneSpec {
        lane: kind,
        size_ratio: None,
        gap: None,
        orientation: None,
        collision: None,
        allow_break: None,
    }
}

fn annotation(id: &str, kind: &str, target: Target, layer: Option<&str>) -> Annotation {
    Annotation {
        id: id.to_string(),
        target,
        kind: kind.to_string(),
        params: None,
        headword: None,
        payload: None,
        value: None,
        layer: layer.map(str::to_string),
        order: None,
        display_order: None,
        contributor: None,
    }
}

fn char_range(node: &str, start: u32, end: u32) -> Target {
    Target::CharRange {
        node: node.to_string(),
        start,
        end,
        marker_id: None,
    }
}

fn content(annotations: Vec<Annotation>) -> Content {
    Content {
        schema: "arrolio.content".to_string(),
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            id: Some("doc-1".to_string()),
            title: Some("垓下歌".to_string()),
            lang: Some("zh-Hant".to_string()),
            direction: Some(Direction::Ltr),
            genre: None,
            contributors: None,
            extra: serde_json::Map::new(),
        },
        body: vec![Block::Section(Section {
            id: "sec-1".to_string(),
            level: 1,
            level_name: None,
            index: None,
            label: None,
            title: vec![Inline::Text(TextInline {
                text: "垓下歌".to_string(),
            })],
            blocks: Vec::new(),
        })],
        annotations: Some(annotations),
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    }
}

fn anchor_for<'a>(document: &'a LayoutDocument, node: &str) -> &'a Anchor {
    document
        .anchors
        .iter()
        .find(|anchor| anchor.source.node == node)
        .unwrap_or_else(|| panic!("anchor for node `{node}`"))
}

fn block_for_anchor<'a>(document: &'a LayoutDocument, anchor: &Anchor) -> &'a TextBlock {
    document
        .pages
        .iter()
        .flat_map(|page| &page.regions)
        .flat_map(|region| &region.items)
        .find_map(|item| match item {
            BoxItem::TextBlock(block) if block.id == anchor.box_id => Some(block),
            _ => None,
        })
        .unwrap_or_else(|| panic!("text block for box `{}`", anchor.box_id))
}

fn placed<'a>(document: &'a LayoutDocument, id: &str) -> &'a PlacedAnnotation {
    document
        .annotations
        .iter()
        .find(|annotation| annotation.annotation == id)
        .unwrap_or_else(|| panic!("annotation `{id}` was not placed"))
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "expected {expected}, got {actual}"
    );
}

/// Expected base-span rect for a single-line block (mirrors the placement
/// pass's proportional line geometry).
fn base_of(block: &TextBlock, start: u32, end: u32) -> Rect {
    let line = &block.lines[0];
    let total: u32 = line
        .items
        .iter()
        .map(|run| match run {
            Run::TextRun(run) => run
                .text
                .as_ref()
                .map(|text| text.chars().count() as u32)
                .unwrap_or(0),
            _ => 0,
        })
        .sum();
    let width = if line.size.width.is_finite() && line.size.width > 0.0 {
        line.size.width
    } else {
        block.rect.width
    };
    let x0 = line.baseline.x + width * (f64::from(start) / f64::from(total));
    let x1 = line.baseline.x + width * (f64::from(end) / f64::from(total));
    Rect {
        x: x0,
        y: block.rect.y,
        width: x1 - x0,
        height: line.size.height,
    }
}

fn hilit_flowables() -> Vec<Flowable> {
    vec![
        HeadingFlowable::new("垓下歌", heading_style())
            .with_id("sec-1")
            .into(),
        TextFlowable::new(vec![ParagraphRun::plain("力拔山兮氣蓋世", 10.0)], style())
            .with_anchor_id("v-0")
            .into(),
        TextFlowable::new(vec![ParagraphRun::plain("時不利兮騅不逝", 10.0)], style())
            .with_anchor_id("v-1")
            .into(),
        TextFlowable::new(vec![ParagraphRun::plain("document body", 10.0)], style())
            .with_anchor_id("doc-1")
            .into(),
    ]
}

#[test]
fn places_annotations_in_every_lane_with_geometry_and_lane_spec_overrides() {
    let spec = layout_spec(vec![
        (
            "pron",
            LaneSpec {
                lane: LaneKind::Over,
                size_ratio: Some(0.25),
                gap: Some(Length::Float(4.0)),
                orientation: Some(LaneOrientation::Rotated),
                collision: Some(Collision::Overlap),
                allow_break: None,
            },
        ),
        (
            "translation",
            LaneSpec {
                lane: LaneKind::InlineAfter,
                gap: Some(Length::Float(3.0)),
                ..lane(LaneKind::InlineAfter)
            },
        ),
        ("collation", lane(LaneKind::Interlinear)),
        (
            "skqs-variant",
            LaneSpec {
                lane: LaneKind::Margin,
                gap: Some(Length::Float(5.0)),
                ..lane(LaneKind::Margin)
            },
        ),
        ("under-kind", lane(LaneKind::Under)),
        ("marks-kind", lane(LaneKind::Marks)),
        ("sideline-kind", lane(LaneKind::SideLine)),
    ]);
    let mut context = FlowContext::new();
    let mut document = layout_flowables_with_context(
        &master(),
        "body",
        &hilit_flowables(),
        document_info(),
        Some(&spec),
        &mut context,
    );
    let v1_box = anchor_for(&document, "v-1").box_id.clone();
    let v1_page = anchor_for(&document, "v-1").page;
    document.anchors.push(Anchor {
        id: Some("anchor-marker-1".to_string()),
        source: AnchorSource {
            node: "marker-1".to_string(),
            offset_range: [0, 7],
        },
        page: v1_page,
        box_id: v1_box,
        glyph_range: Some([3, 6]),
        kind: AnchorKind::Annotation,
    });

    let annotations = vec![
        annotation("a-pron", "pron", char_range("v-1", 4, 5), Some("layer-1")),
        annotation(
            "a-verserange",
            "pron",
            Target::VerseRange {
                line: 1,
                char: Some(0),
                end: Some(2),
                whole: None,
            },
            None,
        ),
        annotation("a-trans", "translation", char_range("v-1", 5, 7), None),
        annotation("a-coll", "collation", char_range("v-1", 0, 2), None),
        annotation(
            "a-quote",
            "collation",
            Target::TextQuote {
                quote: "騅不逝".to_string(),
                verse_hint: Some(1),
            },
            None,
        ),
        annotation("a-see", "see-also", char_range("v-1", 0, 1), None),
        annotation(
            "a-marker",
            "see-also",
            Target::Marker { marker_id: 1 },
            None,
        ),
        annotation(
            "a-comment",
            "commentary",
            char_range("v-1", 4, 5),
            Some("layer-2"),
        ),
        annotation("a-person", "person", char_range("v-0", 0, 2), None),
        annotation("a-unknown", "mystery-kind", char_range("v-1", 0, 1), None),
        annotation(
            "a-title",
            "meaning",
            Target::NodeRef {
                target: NodeRefTarget::Title,
            },
            None,
        ),
        annotation(
            "a-full",
            "commentary",
            Target::NodeRef {
                target: NodeRefTarget::Full,
            },
            None,
        ),
        annotation("a-under", "under-kind", char_range("v-1", 4, 5), None),
        annotation("a-marks", "marks-kind", char_range("v-0", 0, 2), None),
        annotation("a-sideline", "sideline-kind", char_range("v-0", 0, 2), None),
        annotation(
            "a-skqs-1",
            "skqs-variant",
            char_range("v-1", 0, 2),
            Some("layer-3"),
        ),
        annotation("a-skqs-2", "skqs-variant", char_range("v-1", 4, 5), None),
    ];
    let diagnostics = place_annotations(&mut document, &content(annotations), &spec);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(document.annotations.len(), 17);
    assert!(document
        .annotations
        .iter()
        .all(|annotation| annotation.continuation == Some(false)));

    let v1_block = block_for_anchor(&document, anchor_for(&document, "v-1"));
    let v0_block = block_for_anchor(&document, anchor_for(&document, "v-0"));
    let doc_block = block_for_anchor(&document, anchor_for(&document, "doc-1"));
    let sec_block = block_for_anchor(&document, anchor_for(&document, "sec-1"));

    // over — LaneSpec override: size_ratio 0.25 (height 2.5), gap 4,
    // rotated orientation; layer passes through.
    let pron = placed(&document, "a-pron");
    assert_eq!(pron.kind, "pron");
    assert_eq!(pron.lane, "over");
    assert_eq!(pron.layer.as_deref(), Some("layer-1"));
    assert_eq!(pron.orientation, Some(Orientation::Rotated));
    assert_eq!(pron.base_range, Some([4, 5]));
    assert_eq!(
        pron.anchor,
        anchor_for(&document, "v-1")
            .id
            .clone()
            .expect("v-1 anchor id")
    );
    let base = base_of(v1_block, 4, 5);
    assert_close(pron.rect.x, base.x);
    assert_close(pron.rect.width, base.width);
    assert_close(pron.rect.height, 2.5);
    assert_close(pron.rect.y, base.y - 4.0 - 2.5);

    // over — VerseRange target resolved through the `v-{line}` anchor.
    let verse = placed(&document, "a-verserange");
    assert_eq!(verse.lane, "over");
    assert_eq!(verse.base_range, Some([0, 2]));
    assert_eq!(verse.orientation, Some(Orientation::Rotated));

    // inline_after — registry mapping plus LaneSpec gap 3.
    let trans = placed(&document, "a-trans");
    assert_eq!(trans.lane, "inline_after");
    assert_eq!(trans.orientation, Some(Orientation::Upright));
    assert_eq!(trans.base_range, Some([5, 7]));
    let base = base_of(v1_block, 5, 7);
    assert_close(trans.rect.x, base.x + base.width + 3.0);
    assert_close(trans.rect.y, base.y);
    assert_close(trans.rect.width, base.width);
    assert_close(trans.rect.height, base.height);

    // interlinear — registry mapping for collation; default gap 2, height 5.
    let coll = placed(&document, "a-coll");
    assert_eq!(coll.lane, "interlinear");
    assert_eq!(coll.orientation, Some(Orientation::Upright));
    assert_eq!(coll.base_range, Some([0, 2]));
    let base = base_of(v1_block, 0, 2);
    assert_close(coll.rect.x, base.x);
    assert_close(coll.rect.width, base.width);
    assert_close(coll.rect.y, base.y + base.height + 2.0);
    assert_close(coll.rect.height, 5.0);

    // interlinear — TextQuote target with verse hint.
    let quote = placed(&document, "a-quote");
    assert_eq!(quote.lane, "interlinear");
    assert_eq!(quote.base_range, Some([4, 7]));
    assert_eq!(
        quote.anchor,
        anchor_for(&document, "v-1")
            .id
            .clone()
            .expect("v-1 anchor id")
    );

    // marker — registry mapping for see-also: small rect above range start.
    let see = placed(&document, "a-see");
    assert_eq!(see.lane, "marker");
    assert_eq!(see.orientation, Some(Orientation::Upright));
    assert_eq!(see.base_range, Some([0, 1]));
    let base = base_of(v1_block, 0, 1);
    assert_close(see.rect.x, base.x);
    assert_close(see.rect.width, 5.0);
    assert_close(see.rect.height, 5.0);
    assert_close(see.rect.y, base.y - 2.0 - 5.0);

    // marker — `{N}` Marker target resolves against the marker anchor and
    // takes the anchor's glyph range as its base range.
    let marker = placed(&document, "a-marker");
    assert_eq!(marker.lane, "marker");
    assert_eq!(marker.anchor, "anchor-marker-1");
    assert_eq!(marker.base_range, Some([3, 6]));
    let base = base_of(v1_block, 3, 6);
    assert_close(marker.rect.x, base.x);
    assert_close(marker.rect.width, 5.0);
    assert_close(marker.rect.y, base.y - 2.0 - 5.0);

    // annotation — registry mapping for commentary, placed below the block.
    let comment = placed(&document, "a-comment");
    assert_eq!(comment.lane, "annotation");
    assert_eq!(comment.layer.as_deref(), Some("layer-2"));
    assert_eq!(comment.orientation, Some(Orientation::Upright));
    assert_eq!(comment.base_range, Some([4, 5]));
    assert_close(comment.rect.x, v1_block.rect.x);
    assert_close(comment.rect.width, v1_block.rect.width);
    assert_close(comment.rect.y, v1_block.rect.y + v1_block.rect.height + 2.0);
    assert_close(comment.rect.height, 5.0);

    // annotation — person on another block.
    let person = placed(&document, "a-person");
    assert_eq!(person.lane, "annotation");
    assert_eq!(person.base_range, Some([0, 2]));
    assert_close(person.rect.x, v0_block.rect.x);
    assert_close(person.rect.y, v0_block.rect.y + v0_block.rect.height + 2.0);

    // annotation — unknown kind falls back to the annotation lane and
    // collision-stacks below the earlier commentary placement.
    let unknown = placed(&document, "a-unknown");
    assert_eq!(unknown.lane, "annotation");
    assert_eq!(unknown.base_range, Some([0, 1]));
    assert_close(unknown.rect.x, comment.rect.x);
    assert_close(unknown.rect.y, comment.rect.y + comment.rect.height + 2.0);

    // NodeRef title maps to the first content section anchor, whose glyph
    // range is the whole block.
    let title = placed(&document, "a-title");
    assert_eq!(title.lane, "annotation");
    assert_eq!(
        title.anchor,
        anchor_for(&document, "sec-1")
            .id
            .clone()
            .expect("sec-1 anchor id")
    );
    assert_eq!(title.base_range, anchor_for(&document, "sec-1").glyph_range);
    assert_eq!(title.base_range, Some([0, 3]));
    assert_eq!(sec_block.lines.len(), 1);

    // NodeRef full maps to the content meta id anchor.
    let full = placed(&document, "a-full");
    assert_eq!(full.lane, "annotation");
    assert_eq!(
        full.anchor,
        anchor_for(&document, "doc-1")
            .id
            .clone()
            .expect("doc-1 anchor id")
    );
    assert_eq!(full.base_range, anchor_for(&document, "doc-1").glyph_range);
    assert_eq!(full.base_range, Some([0, 13]));
    assert_eq!(doc_block.lines.len(), 1);

    // under — LaneSpec lane override below the base.
    let under = placed(&document, "a-under");
    assert_eq!(under.lane, "under");
    assert_eq!(under.base_range, Some([4, 5]));
    let base = base_of(v1_block, 4, 5);
    assert_close(under.rect.x, base.x);
    assert_close(under.rect.width, base.width);
    assert_close(under.rect.y, base.y + base.height + 2.0);
    assert_close(under.rect.height, 5.0);

    // marks — the base rect itself.
    let marks = placed(&document, "a-marks");
    assert_eq!(marks.lane, "marks");
    assert_eq!(marks.base_range, Some([0, 2]));
    let base = base_of(v0_block, 0, 2);
    assert_close(marks.rect.x, base.x);
    assert_close(marks.rect.y, base.y);
    assert_close(marks.rect.width, base.width);
    assert_close(marks.rect.height, base.height);

    // side-line — thin line spanning the base below it.
    let sideline = placed(&document, "a-sideline");
    assert_eq!(sideline.lane, "side-line");
    assert_eq!(sideline.base_range, Some([0, 2]));
    assert_close(sideline.rect.x, base.x);
    assert_close(sideline.rect.width, base.width);
    assert_close(sideline.rect.y, base.y + base.height + 2.0);
    assert_close(sideline.rect.height, 1.0);

    // margin — registry mapping for skqs-variant; page margin (right) and
    // vertical collision stacking with the lane gap of 5.
    let skqs1 = placed(&document, "a-skqs-1");
    let skqs2 = placed(&document, "a-skqs-2");
    assert_eq!(skqs1.lane, "margin");
    assert_eq!(skqs2.lane, "margin");
    assert_eq!(skqs1.layer.as_deref(), Some("layer-3"));
    assert_eq!(skqs1.orientation, Some(Orientation::Upright));
    assert_eq!(skqs1.base_range, Some([0, 2]));
    assert_eq!(skqs2.base_range, Some([4, 5]));
    assert!(skqs1.rect.x > v1_block.rect.x + v1_block.rect.width);
    assert!(skqs1.rect.width > 0.0);
    assert_close(skqs1.rect.height, 5.0);
    assert_close(skqs1.rect.y, v1_block.rect.y);
    assert_close(skqs1.rect.x, v1_block.rect.x + v1_block.rect.width + 5.0);
    assert_close(skqs2.rect.x, skqs1.rect.x);
    assert_close(skqs2.rect.width, skqs1.rect.width);
    assert_close(skqs2.rect.y, skqs1.rect.y + skqs1.rect.height + 5.0);
}

#[test]
fn unresolved_targets_emit_typed_diagnostics_and_are_not_placed() {
    let spec = empty_layout_spec();
    let flowables: Vec<Flowable> =
        vec![
            TextFlowable::new(vec![ParagraphRun::plain("時不利兮騅不逝", 10.0)], style())
                .with_anchor_id("v-1")
                .into(),
        ];
    let mut context = FlowContext::new();
    let mut document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(&spec),
        &mut context,
    );
    document.anchors.push(Anchor {
        id: Some("anchor-dangling".to_string()),
        source: AnchorSource {
            node: "dangling".to_string(),
            offset_range: [0, 1],
        },
        page: 1,
        box_id: "missing-box".to_string(),
        glyph_range: Some([0, 1]),
        kind: AnchorKind::Structure,
    });
    let annotations = vec![
        annotation("u-missing-node", "pron", char_range("no-node", 0, 1), None),
        annotation("u-marker", "pron", Target::Marker { marker_id: 42 }, None),
        annotation("u-out-of-range", "pron", char_range("v-1", 0, 100), None),
        annotation("u-dangling", "pron", char_range("dangling", 0, 1), None),
        annotation(
            "u-quote-missing",
            "pron",
            Target::TextQuote {
                quote: "不存在".to_string(),
                verse_hint: None,
            },
            None,
        ),
        annotation(
            "u-verseline-missing",
            "pron",
            Target::VerseRange {
                line: 7,
                char: None,
                end: None,
                whole: None,
            },
            None,
        ),
        annotation(
            "u-full-missing",
            "pron",
            Target::NodeRef {
                target: NodeRefTarget::Full,
            },
            None,
        ),
        annotation("u-valid", "pron", char_range("v-1", 0, 2), None),
        annotation(
            "u-quote-ambiguous",
            "pron",
            Target::TextQuote {
                quote: "不".to_string(),
                verse_hint: None,
            },
            None,
        ),
    ];
    let diagnostics = place_annotations(&mut document, &content(annotations), &spec);
    let codes: Vec<&str> = diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert_eq!(
        codes,
        vec![
            "ARO-CONTENT-001",
            "ARO-CONTENT-001",
            "ARO-CONTENT-003",
            "ARO-PSM-002",
            "ARO-CONTENT-001",
            "ARO-CONTENT-001",
            "ARO-CONTENT-001",
            "ARO-CONTENT-005",
        ]
    );
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(diagnostics[2].severity, Severity::Error);
    assert_eq!(diagnostics[3].severity, Severity::Error);
    assert_eq!(diagnostics[7].severity, Severity::Warning);
    // The diagnostics are also appended to the PSM loss ledger.
    assert_eq!(document.diagnostics.len(), diagnostics.len());

    let ids: Vec<&str> = document
        .annotations
        .iter()
        .map(|annotation| annotation.annotation.as_str())
        .collect();
    assert_eq!(ids, vec!["u-valid", "u-quote-ambiguous"]);

    let valid = placed(&document, "u-valid");
    assert_eq!(valid.lane, "over");
    assert_eq!(valid.base_range, Some([0, 2]));
    assert_eq!(
        valid.anchor,
        anchor_for(&document, "v-1")
            .id
            .clone()
            .expect("v-1 anchor id")
    );

    // The ambiguous quote is still placed at its first occurrence and
    // reported with ARO-CONTENT-005.
    let ambiguous = placed(&document, "u-quote-ambiguous");
    assert_eq!(ambiguous.lane, "over");
    assert_eq!(ambiguous.base_range, Some([1, 2]));
}

#[test]
fn annotation_lane_uses_the_page_annotation_region_when_present() {
    let spec = empty_layout_spec();
    let flowables: Vec<Flowable> =
        vec![
            TextFlowable::new(vec![ParagraphRun::plain("時不利兮騅不逝", 10.0)], style())
                .with_anchor_id("v-1")
                .into(),
        ];
    let mut context = FlowContext::new();
    let mut document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(&spec),
        &mut context,
    );
    // A footnote region is present too; the `annotation` region wins.
    document.pages[0].regions.push(Region {
        name: "footnote".to_string(),
        rect: Rect {
            x: 10.0,
            y: 600.0,
            width: 100.0,
            height: 40.0,
        },
        items: Vec::new(),
    });
    document.pages[0].regions.push(Region {
        name: "annotation".to_string(),
        rect: Rect {
            x: 50.0,
            y: 700.0,
            width: 400.0,
            height: 80.0,
        },
        items: Vec::new(),
    });
    let annotations = vec![
        annotation("r-1", "commentary", char_range("v-1", 0, 2), None),
        annotation("r-2", "commentary", char_range("v-1", 4, 5), None),
    ];
    let diagnostics = place_annotations(&mut document, &content(annotations), &spec);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );

    let r1 = placed(&document, "r-1");
    let r2 = placed(&document, "r-2");
    assert_eq!(r1.lane, "annotation");
    assert_close(r1.rect.x, 50.0);
    assert_close(r1.rect.y, 700.0);
    assert_close(r1.rect.width, 400.0);
    assert_close(r1.rect.height, 5.0);
    // Second annotation stacks below the first with the default 2pt gap.
    assert_close(r2.rect.x, 50.0);
    assert_close(r2.rect.y, 700.0 + 5.0 + 2.0);
}

#[test]
fn existing_footnote_annotations_are_untouched_and_footnote_region_is_reused() {
    let spec = empty_layout_spec();
    let footnote = Footnote::new("1", vec!["Footnote body text.".to_string()]).with_id("fn1");
    let flowables: Vec<Flowable> = vec![
        TextFlowable::new(vec![ParagraphRun::plain("Body text", 10.0)], style())
            .with_anchor_id("v-1")
            .into(),
        Flowable::FootnoteMarker(FootnoteMarkerFlowable::new(footnote)),
    ];
    let mut context = FlowContext::new();
    let mut document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(&spec),
        &mut context,
    );
    let existing = document.annotations.clone();
    assert_eq!(existing.len(), 1);
    assert_eq!(existing[0].kind, "footnote");
    let footnote_region = document.pages[0]
        .regions
        .iter()
        .find(|region| region.name == "footnote")
        .expect("footnote region")
        .rect;

    let content = content(vec![annotation(
        "c-1",
        "commentary",
        char_range("v-1", 0, 4),
        None,
    )]);
    let diagnostics = place_annotations(&mut document, &content, &spec);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(document.annotations.len(), 2);
    assert_eq!(document.annotations[0], existing[0]);

    let placed_commentary = &document.annotations[1];
    assert_eq!(placed_commentary.annotation, "c-1");
    assert_eq!(placed_commentary.lane, "annotation");
    assert_close(placed_commentary.rect.x, footnote_region.x);
    assert_close(placed_commentary.rect.y, footnote_region.y);
    assert_close(placed_commentary.rect.width, footnote_region.width);
    assert_close(placed_commentary.rect.height, 5.0);
}

#[test]
fn cham_adapter_output_places_into_lanes_from_the_kind_registry() {
    let input = json!({
        "meta": {
            "type": "primary",
            "id": 7,
            "title": "靜夜思",
            "genre": "poetry",
            "hierarchy": [{ "level": "篇", "index": 1, "label": "靜夜思" }],
            "contributors": [
                { "ref": "C1", "role": "annotator", "title": "注釋者" }
            ],
            "date": { "dynasty": "唐" }
        },
        "textBlocks": [
            { "sectionIndex": 0, "text": "床前明月光" },
            { "sectionIndex": 0, "text": "疑是地上霜" }
        ],
        "markers": {
            "1": { "id": 1, "blockIndex": 1, "offset": 2, "length": 1, "text": "地" }
        },
        "sections": [
            {
                "name": "注釋",
                "meta": {
                    "contributor": "C1",
                    "role": "annotator",
                    "dynasty": "唐",
                    "nature": "gu"
                },
                "entries": [
                    {
                        "target": { "type": "marker", "markerId": 1 },
                        "kind": "pron",
                        "headword": "地",
                        "value": "di4"
                    },
                    {
                        "target": "@title",
                        "kind": "commentary",
                        "value": "全詩"
                    },
                    {
                        "target": "@full",
                        "kind": "translation",
                        "value": "translation"
                    }
                ]
            }
        ]
    });
    let content = facade::content_from_cham(&input.to_string()).expect("CHAM converts");
    assert_eq!(
        content.annotations.as_ref().map(Vec::len),
        Some(3),
        "expected three CHAM annotations"
    );

    let spec = empty_layout_spec();
    let flowables: Vec<Flowable> = vec![
        HeadingFlowable::new("靜夜思", heading_style())
            .with_id("sec-1")
            .into(),
        TextFlowable::new(vec![ParagraphRun::plain("床前明月光", 10.0)], style())
            .with_anchor_id("v-0")
            .into(),
        TextFlowable::new(vec![ParagraphRun::plain("疑是地上霜", 10.0)], style())
            .with_anchor_id("v-1")
            .into(),
        TextFlowable::new(vec![ParagraphRun::plain("全詩", 10.0)], style())
            .with_anchor_id("cham-7")
            .into(),
    ];
    let mut context = FlowContext::new();
    let mut document = layout_flowables_with_context(
        &master(),
        "body",
        &flowables,
        document_info(),
        Some(&spec),
        &mut context,
    );
    let diagnostics = place_annotations(&mut document, &content, &spec);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    assert_eq!(document.annotations.len(), 3);

    let pron = placed(&document, "ann-1");
    assert_eq!(pron.kind, "pron");
    assert_eq!(pron.lane, "over");
    assert_eq!(pron.layer.as_deref(), Some("layer-1"));
    assert_eq!(pron.base_range, Some([2, 3]));
    assert_eq!(
        pron.anchor,
        anchor_for(&document, "v-1")
            .id
            .clone()
            .expect("v-1 anchor id")
    );

    let commentary = placed(&document, "ann-2");
    assert_eq!(commentary.kind, "commentary");
    assert_eq!(commentary.lane, "annotation");
    assert_eq!(commentary.base_range, Some([0, 3]));
    assert_eq!(
        commentary.anchor,
        anchor_for(&document, "sec-1")
            .id
            .clone()
            .expect("sec-1 anchor id")
    );

    let translation = placed(&document, "ann-3");
    assert_eq!(translation.kind, "translation");
    assert_eq!(translation.lane, "inline_after");
    assert_eq!(translation.base_range, Some([0, 2]));
    assert_eq!(
        translation.anchor,
        anchor_for(&document, "cham-7")
            .id
            .clone()
            .expect("cham-7 anchor id")
    );
}

fn sample_flavor_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/flavors/sample")
}

fn minimal_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<doc xmlns="https://example.org/ns" type="presentation">
  <bibdata type="standard">
    <title language="en" type="main">Pipeline test</title>
    <docidentifier>TEST 1</docidentifier>
    <edition>1</edition>
  </bibdata>
  <sections>
    <clause id="c1">
      <fmt-title depth="1"><semx element="title">Introduction</semx></fmt-title>
      <p>Hello, world.</p>
    </clause>
  </sections>
</doc>
"#
}

#[test]
fn pipeline_and_facade_variants_place_content_annotations() {
    let pipeline = ConfigDrivenPipeline::new(sample_flavor_dir()).expect("pipeline loads");
    let metadata = Metadata::new();
    let psm = pipeline
        .layout_psm(minimal_xml(), &metadata)
        .expect("layouts PSM");
    let anchor = psm
        .anchors
        .iter()
        .find(|anchor| anchor.source.offset_range[1] >= 1 && !anchor.source.node.is_empty())
        .expect("laid-out anchor")
        .clone();
    let content = content(vec![annotation(
        "w-1",
        "pron",
        char_range(&anchor.source.node, 0, 1),
        Some("layer-1"),
    )]);

    let mut psm_copy = psm.clone();
    let diagnostics = pipeline.place_annotations(&mut psm_copy, &content);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics: {diagnostics:?}"
    );
    let placed_w = placed(&psm_copy, "w-1");
    assert_eq!(placed_w.lane, "over");
    assert_eq!(placed_w.kind, "pron");
    assert_eq!(
        placed_w.anchor,
        anchor.id.clone().expect("layout anchors carry ids")
    );

    let output = facade::layout_flavor_with_content(minimal_xml(), &pipeline, &metadata, &content)
        .expect("layouts flavor with content");
    assert!(output
        .psm
        .annotations
        .iter()
        .any(|annotation| annotation.annotation == "w-1" && annotation.lane == "over"));
}
