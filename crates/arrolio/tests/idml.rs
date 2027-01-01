use std::collections::BTreeMap;

use arrolio::common::{
    Alignment, BoxEdges, BreakValue, Breaks, DecorationKind, FontStyle, FontWeight, Indent, Keep,
    Length, Size, Space, Style,
};
use arrolio::content::{inlines_plain_text, Block, Content, Inline, Meta, Para, Span, TextInline};
use arrolio::diagnostics::Severity;
use arrolio::idml::{parse_idml, to_idml, IDML_MIMETYPE};
use arrolio::layoutspec::{
    Columns, Layer, LayoutSpec, Margins, PageMaster, PageSize, RegionSide, RegionSpec,
};
use arrolio::zip::{crc32, read_zip, write_zip};
use arrolio::ModelError;

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="designmap.xml" media-type="application/vnd.adobe.indesign-idml-package+xml"/>
  </rootfiles>
</container>"#;

const DESIGNMAP: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="17.0" Self="d" StoryList="u1" Name="Test Document" Language="en">
  <idPkg:Styles src="Resources/Styles.xml"/>
  <idPkg:Fonts src="Resources/Fonts.xml"/>
  <Layer Self="layer-main" Name="Main" Visible="true" Locked="false"/>
  <Layer Self="layer-notes" Name="Notes" Visible="false" Locked="true"/>
  <DocumentPreference PageWidth="612" PageHeight="792" PagesPerDocument="1" FacingPages="false" PageOrientation="Portrait"/>
  <idPkg:Spread src="Spreads/Spread_s1.xml"/>
  <idPkg:Story src="Stories/Story_u1.xml"/>
</Document>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="17.0">
  <RootParagraphStyleGroup Self="g1">
    <ParagraphStyle Self="ParagraphStyle/Heading" Name="Heading" PointSize="18" FillColor="Color/Black" FontStyle="Bold" Justification="CenterAlign" SpaceAfter="12" KeepWithNext="1" StartParagraph="NextPage">
      <Properties>
        <BasedOn type="string">$ID/[No paragraph style]</BasedOn>
        <AppliedFont type="string">Helvetica</AppliedFont>
        <Leading type="unit">22</Leading>
      </Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/Body" Name="Body" PointSize="11" FillColor="Color/Black" FontStyle="Regular" Justification="LeftJustified" SpaceBefore="0" SpaceAfter="6" LeftIndent="12" RightIndent="0" FirstLineIndent="18" KeepAllLinesTogether="true">
      <Properties>
        <AppliedFont type="string">Times New Roman</AppliedFont>
        <Leading type="unit">14</Leading>
      </Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>
  <RootCharacterStyleGroup Self="g2">
    <CharacterStyle Self="CharacterStyle/Emphasis" Name="Emphasis" FontStyle="Italic" FillColor="Color/Red" Underline="true" PointSize="10">
      <Properties>
        <AppliedFont type="string">Times New Roman</AppliedFont>
      </Properties>
    </CharacterStyle>
  </RootCharacterStyleGroup>
</idPkg:Styles>"#;

const FONTS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Fonts xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="17.0">
  <FontFamily Self="f1" Name="Times New Roman">
    <Font Self="f1a" FontFamily="Times New Roman" Name="Times New Roman Regular" PostScriptName="TimesNewRomanPSMT" FontStyleName="Regular" FontType="OpenTypeCFF" Status="Installed"/>
  </FontFamily>
  <FontFamily Self="f2" Name="Helvetica">
    <Font Self="f2a" FontFamily="Helvetica" Name="Helvetica Regular" PostScriptName="Helvetica" FontStyleName="Regular" FontType="TrueType" Status="Installed"/>
  </FontFamily>
</idPkg:Fonts>"#;

const STORY: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="17.0">
  <Story Self="u1" StoryTitle="$ID/">
    <StoryPreference FrameType="TextFrameType" StoryOrientation="Horizontal" StoryDirection="LeftToRightDirection"/>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Heading">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>Chapter One</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Body">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>Hello </Content>
      </CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/Emphasis">
        <Content>world</Content>
        <Br/>
        <Content>again</Content>
      </CharacterStyleRange>
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/$ID/[No character style]">
        <Content>!</Content>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;

const SPREAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="17.0">
  <Spread Self="s1" PageCount="1">
    <Page Self="p1" Name="1" GeometricBounds="0 0 792 612" AppliedMaster="A-Master">
      <MarginPreference ColumnCount="2" ColumnGutter="18" Top="72" Bottom="72" Left="60" Right="54"/>
    </Page>
    <TextFrame Self="tf1" ParentStory="u1" PreviousTextFrame="n" NextTextFrame="n" ContentType="TextType" GeometricBounds="72 60 720 558"/>
  </Spread>
</idPkg:Spread>"#;

fn zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let entries: Vec<(String, Vec<u8>)> = entries
        .iter()
        .map(|(name, data)| ((*name).to_string(), data.as_bytes().to_vec()))
        .collect();
    write_zip(&entries).expect("ZIP encodes")
}

fn fixture_package() -> Vec<u8> {
    zip(&[
        ("mimetype", IDML_MIMETYPE),
        ("META-INF/container.xml", CONTAINER),
        ("designmap.xml", DESIGNMAP),
        ("Resources/Styles.xml", STYLES),
        ("Resources/Fonts.xml", FONTS),
        ("Stories/Story_u1.xml", STORY),
        ("Spreads/Spread_s1.xml", SPREAD),
    ])
}

fn text(value: &str) -> Inline {
    Inline::Text(TextInline {
        text: value.to_string(),
    })
}

fn span(role: &str, inlines: Vec<Inline>) -> Inline {
    Inline::Span(Span {
        id: None,
        role: role.to_string(),
        inlines,
    })
}

fn para(id: &str, inlines: Vec<Inline>) -> Block {
    Block::Para(Para {
        id: id.to_string(),
        inlines,
    })
}

#[test]
fn parses_an_indesign_style_idml_package() {
    let package = fixture_package();
    let parsed = parse_idml(&package).expect("fixture package parses");
    assert!(
        parsed.diagnostics.is_empty(),
        "clean fixture should have no diagnostics: {:?}",
        parsed.diagnostics
    );

    let content = &parsed.content;
    assert_eq!(content.meta.title.as_deref(), Some("Test Document"));
    assert_eq!(content.meta.lang.as_deref(), Some("en"));
    assert_eq!(content.body.len(), 2);

    // Paragraph 1: heading style wraps a single default run.
    let Block::Para(first) = &content.body[0] else {
        panic!("first block should be a para");
    };
    assert_eq!(
        first.inlines,
        vec![span("ParagraphStyle/Heading", vec![text("Chapter One")])]
    );

    // Paragraph 2: body style wraps plain text / emphasis span / plain text;
    // the <Br/> becomes a newline inside the emphasis run.
    let Block::Para(second) = &content.body[1] else {
        panic!("second block should be a para");
    };
    assert_eq!(
        second.inlines,
        vec![span(
            "ParagraphStyle/Body",
            vec![
                text("Hello "),
                span("CharacterStyle/Emphasis", vec![text("world\nagain")]),
                text("!"),
            ],
        )]
    );
    assert_eq!(inlines_plain_text(&second.inlines), "Hello world\nagain!");

    // Page master from the spread page + margin preference.
    let spec = &parsed.layout_spec;
    let master = spec
        .page_masters
        .get("A-Master")
        .expect("page master keyed by AppliedMaster");
    assert_eq!(
        master.size,
        PageSize::Custom(Size {
            width: 612.0,
            height: 792.0,
        })
    );
    assert_eq!(
        master.margins,
        Margins::Edges(BoxEdges {
            top: Some(Length::Float(72.0)),
            right: Some(Length::Float(54.0)),
            bottom: Some(Length::Float(72.0)),
            left: Some(Length::Float(60.0)),
            start: None,
            end: None,
        })
    );
    assert_eq!(
        master.columns,
        Some(Columns {
            count: 2,
            gap: Some(Length::Float(18.0)),
            width: None,
            rule: None,
        })
    );
    let body_region = master.regions.get("body").expect("body region");
    assert_eq!(body_region.name, "body");
    assert_eq!(body_region.side, Some(RegionSide::Body));

    // Styles.
    let styles = spec.styles.as_ref().expect("styles mapped");
    assert_eq!(styles.len(), 3);

    let heading = styles.get("ParagraphStyle/Heading").expect("Heading style");
    assert_eq!(heading.font.as_deref(), Some("Helvetica"));
    assert_eq!(heading.size, Some(Length::Float(18.0)));
    assert_eq!(heading.leading, Some(Length::Float(22.0)));
    assert_eq!(heading.color.as_deref(), Some("Color/Black"));
    assert_eq!(
        heading.font_weight,
        Some(FontWeight::Name("bold".to_string()))
    );
    assert_eq!(heading.font_style, None);
    assert_eq!(heading.align, Some(Alignment::Center));
    assert_eq!(
        heading.space,
        Some(Space {
            before: None,
            after: Some(Length::Float(12.0)),
        })
    );
    assert_eq!(
        heading.keep,
        Some(Keep {
            with_next: Some(true),
            together: None,
            first: None,
            last: None,
            widows: None,
            orphans: None,
        })
    );
    assert_eq!(
        heading.breaks,
        Some(Breaks {
            before: Some(BreakValue::Page),
            after: None,
            inside: None,
        })
    );
    assert_eq!(
        heading.extra.get("based_on").and_then(|v| v.as_str()),
        Some("$ID/[No paragraph style]")
    );

    let body = styles.get("ParagraphStyle/Body").expect("Body style");
    assert_eq!(body.font.as_deref(), Some("Times New Roman"));
    assert_eq!(body.size, Some(Length::Float(11.0)));
    assert_eq!(body.leading, Some(Length::Float(14.0)));
    assert_eq!(body.font_style, Some(FontStyle::Normal));
    assert_eq!(body.align, Some(Alignment::Justify));
    assert_eq!(
        body.space,
        Some(Space {
            before: Some(Length::Float(0.0)),
            after: Some(Length::Float(6.0)),
        })
    );
    assert_eq!(
        body.keep,
        Some(Keep {
            with_next: None,
            together: Some(true),
            first: None,
            last: None,
            widows: None,
            orphans: None,
        })
    );
    match body.indent.as_ref().expect("indent map") {
        Indent::Structured(map) => {
            assert_eq!(map.get("left").and_then(|v| v.as_f64()), Some(12.0));
            assert_eq!(map.get("right").and_then(|v| v.as_f64()), Some(0.0));
            assert_eq!(map.get("first_line").and_then(|v| v.as_f64()), Some(18.0));
        }
        other => panic!("expected structured indent, got {other:?}"),
    }

    let emphasis = styles
        .get("CharacterStyle/Emphasis")
        .expect("Emphasis style");
    assert_eq!(emphasis.font.as_deref(), Some("Times New Roman"));
    assert_eq!(emphasis.size, Some(Length::Float(10.0)));
    assert_eq!(emphasis.color.as_deref(), Some("Color/Red"));
    assert_eq!(emphasis.font_style, Some(FontStyle::Italic));
    assert_eq!(emphasis.decoration, Some(DecorationKind::Underline));

    // Layers from the designmap.
    let layers = spec.layers.as_ref().expect("layers");
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].id, "layer-main");
    assert_eq!(layers[0].name.as_deref(), Some("Main"));
    assert_eq!(layers[1].id, "layer-notes");
    assert_eq!(layers[1].name.as_deref(), Some("Notes"));
}

#[test]
fn missing_parts_and_unknown_elements_produce_diagnostics() {
    let designmap = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Document DOMVersion="17.0" Self="d">
  <Layer Self="l1" Name="Layer"/>
</Document>"#;
    let story = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="17.0">
  <Story Self="u1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/Missing">
      <CharacterStyleRange>
        <Content>Kept text</Content>
        <Bogus><Content>dropped</Content></Bogus>
      </CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>"#;
    let package = zip(&[
        ("mimetype", IDML_MIMETYPE),
        ("designmap.xml", designmap),
        ("Stories/Story_u1.xml", story),
    ]);
    let parsed = parse_idml(&package).expect("package still parses");
    assert_eq!(
        inlines_plain_text(match &parsed.content.body[0] {
            Block::Para(para) => &para.inlines,
            other => panic!("expected para, got {other:?}"),
        }),
        "Kept text"
    );
    let codes: Vec<&str> = parsed
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert!(
        codes.contains(&"ARO-IDML-001"),
        "missing parts expected in {codes:?}"
    );
    assert!(
        codes.contains(&"ARO-IDML-002"),
        "unsupported element expected in {codes:?}"
    );
    assert!(
        parsed
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity == Severity::Warning),
        "mapping diagnostics are warnings"
    );
}

#[test]
fn malformed_xml_part_is_diagnosed_not_fatal() {
    let story = "<idPkg:Story><Story></idPkg:Story>";
    let package = zip(&[
        ("mimetype", IDML_MIMETYPE),
        ("designmap.xml", "<Document Self=\"d\"/>"),
        ("Stories/Story_bad.xml", story),
    ]);
    let parsed = parse_idml(&package).expect("package still parses");
    assert!(parsed
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "ARO-IDML-005"));
}

#[test]
fn rejects_non_zip_and_missing_mimetype() {
    let error = parse_idml(b"not a zip archive").expect_err("non-zip rejected");
    assert!(matches!(error, ModelError::Zip(_)), "got {error:?}");

    let missing = zip(&[("designmap.xml", "<Document/>")]);
    let error = parse_idml(&missing).expect_err("missing mimetype rejected");
    assert!(matches!(error, ModelError::Validation(_)), "got {error:?}");

    let wrong = zip(&[("mimetype", "application/epub+zip")]);
    let error = parse_idml(&wrong).expect_err("wrong mimetype rejected");
    assert!(matches!(error, ModelError::Validation(_)), "got {error:?}");
}

fn sample_content() -> Content {
    Content {
        schema: "arrolio.content".to_string(),
        schema_version: "0.1.0".to_string(),
        meta: Meta {
            id: None,
            title: Some("Sample".to_string()),
            lang: Some("en".to_string()),
            direction: None,
            genre: None,
            contributors: None,
            extra: serde_json::Map::new(),
        },
        body: vec![
            para(
                "p1",
                vec![span("ParagraphStyle/Heading", vec![text("Chapter One")])],
            ),
            para(
                "p2",
                vec![span(
                    "ParagraphStyle/Body",
                    vec![
                        text("Hello "),
                        span("CharacterStyle/Emphasis", vec![text("world")]),
                        text("!"),
                    ],
                )],
            ),
            para(
                "p3",
                vec![span(
                    "ParagraphStyle/Body",
                    vec![text("Line one\nLine two")],
                )],
            ),
        ],
        annotations: None,
        annotation_layers: None,
        hierarchy: None,
        publication: None,
        resources: None,
        diagnostics: None,
    }
}

fn sample_spec() -> LayoutSpec {
    let mut styles = BTreeMap::new();
    styles.insert(
        "ParagraphStyle/Heading".to_string(),
        Style {
            font: Some("Helvetica".to_string()),
            size: Some(Length::Float(18.0)),
            leading: Some(Length::Float(22.0)),
            color: Some("Color/Black".to_string()),
            font_weight: Some(FontWeight::Name("bold".to_string())),
            align: Some(Alignment::Center),
            space: Some(Space {
                before: None,
                after: Some(Length::Float(12.0)),
            }),
            keep: Some(Keep {
                with_next: Some(true),
                together: None,
                first: None,
                last: None,
                widows: None,
                orphans: None,
            }),
            breaks: Some(Breaks {
                before: Some(BreakValue::Page),
                after: None,
                inside: None,
            }),
            ..Style::default()
        },
    );
    styles.insert(
        "ParagraphStyle/Body".to_string(),
        Style {
            font: Some("Times New Roman".to_string()),
            size: Some(Length::Float(11.0)),
            leading: Some(Length::Float(14.0)),
            color: Some("Color/Black".to_string()),
            font_style: Some(FontStyle::Normal),
            align: Some(Alignment::Justify),
            indent: Some(Indent::Structured({
                let mut map = serde_json::Map::new();
                map.insert("left".to_string(), serde_json::json!(12.0));
                map.insert("right".to_string(), serde_json::json!(0.0));
                map.insert("first_line".to_string(), serde_json::json!(18.0));
                map
            })),
            space: Some(Space {
                before: Some(Length::Float(0.0)),
                after: Some(Length::Float(6.0)),
            }),
            keep: Some(Keep {
                with_next: None,
                together: Some(true),
                first: None,
                last: None,
                widows: None,
                orphans: None,
            }),
            ..Style::default()
        },
    );
    styles.insert(
        "CharacterStyle/Emphasis".to_string(),
        Style {
            font: Some("Times New Roman".to_string()),
            size: Some(Length::Float(10.0)),
            color: Some("Color/Red".to_string()),
            font_style: Some(FontStyle::Italic),
            decoration: Some(DecorationKind::Underline),
            ..Style::default()
        },
    );

    let mut regions = BTreeMap::new();
    regions.insert(
        "body".to_string(),
        RegionSpec {
            name: "body".to_string(),
            side: Some(RegionSide::Body),
            extent: None,
            margin: None,
            alignment: None,
        },
    );
    let mut page_masters = BTreeMap::new();
    page_masters.insert(
        "A-Master".to_string(),
        PageMaster {
            size: PageSize::Custom(Size {
                width: 612.0,
                height: 792.0,
            }),
            margins: Margins::Edges(BoxEdges {
                top: Some(Length::Float(72.0)),
                right: Some(Length::Float(54.0)),
                bottom: Some(Length::Float(72.0)),
                left: Some(Length::Float(60.0)),
                start: None,
                end: None,
            }),
            bleed: None,
            regions,
            columns: Some(Columns {
                count: 2,
                gap: Some(Length::Float(18.0)),
                width: None,
                rule: None,
            }),
            character_grid: None,
            furniture: None,
        },
    );

    LayoutSpec {
        schema: "arrolio.layoutspec".to_string(),
        schema_version: "0.1.0".to_string(),
        page_masters,
        styles: Some(styles),
        rules: None,
        streams: None,
        annotation_lanes: None,
        generated: None,
        layers: Some(vec![Layer {
            id: "layer-main".to_string(),
            name: Some("Main".to_string()),
            default: Some(true),
            conditions: None,
        }]),
        hierarchy: None,
        publication: None,
    }
}

#[test]
fn exports_a_deterministic_idml_package() {
    let content = sample_content();
    let spec = sample_spec();
    let first = to_idml(&content, &spec).expect("export");
    let second = to_idml(&content, &spec).expect("export again");
    assert_eq!(first, second, "export is byte-deterministic");

    // mimetype is the first local entry and stored (method 0).
    assert_eq!(
        u32::from_le_bytes(first[0..4].try_into().unwrap()),
        0x0403_4b50
    );
    assert_eq!(u16::from_le_bytes(first[8..10].try_into().unwrap()), 0);
    let name_len = u16::from_le_bytes(first[26..28].try_into().unwrap()) as usize;
    assert_eq!(&first[30..30 + name_len], b"mimetype");

    let entries = read_zip(&first).expect("export is a readable ZIP");
    assert_eq!(
        entries.get("mimetype").map(Vec::as_slice),
        Some(IDML_MIMETYPE.as_bytes())
    );
    for expected in [
        "META-INF/container.xml",
        "designmap.xml",
        "Resources/Styles.xml",
        "Resources/Fonts.xml",
        "Resources/Preferences.xml",
        "Stories/Story_u1.xml",
        "Spreads/Spread_s1.xml",
    ] {
        assert!(entries.contains_key(expected), "missing entry {expected}");
    }
}

#[test]
fn export_parse_round_trip_preserves_content_and_layout() {
    let content = sample_content();
    let spec = sample_spec();
    let package = to_idml(&content, &spec).expect("export");
    let parsed = parse_idml(&package).expect("exported package parses");
    assert!(
        parsed.diagnostics.is_empty(),
        "own export should parse cleanly: {:?}",
        parsed.diagnostics
    );

    assert_eq!(parsed.content.meta.title, content.meta.title);
    assert_eq!(parsed.content.meta.lang, content.meta.lang);
    assert_eq!(parsed.content.body.len(), content.body.len());
    for (original, round_tripped) in content.body.iter().zip(parsed.content.body.iter()) {
        let (Block::Para(original), Block::Para(round_tripped)) = (original, round_tripped) else {
            panic!("expected paragraphs");
        };
        assert_eq!(round_tripped.inlines, original.inlines);
        assert_eq!(
            inlines_plain_text(&round_tripped.inlines),
            inlines_plain_text(&original.inlines)
        );
    }

    assert_eq!(parsed.layout_spec, spec, "LayoutSpec round-trips");

    // Export -> parse -> export is byte-stable.
    let again = parsed.export_idml().expect("re-export");
    assert_eq!(again, package, "re-export is byte-identical");
}

#[test]
fn zip_reader_supports_deflate_entries() {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    let data = b"deflate payload repeated repeated repeated repeated".to_vec();
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&data).expect("deflate encode");
    let compressed = encoder.finish().expect("deflate finish");
    let name = b"hello.txt";
    let crc = crc32(&data);

    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0x0021u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&compressed);

    let central_offset = out.len() as u32;
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0x0021u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name);
    let central_size = (out.len() as u32) - central_offset;

    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    let entries = read_zip(&out).expect("deflate ZIP reads");
    assert_eq!(
        entries.get("hello.txt").map(Vec::as_slice),
        Some(data.as_slice())
    );

    // Truncated archives are rejected cleanly.
    assert!(read_zip(&out[..out.len() - 10]).is_err());
}

#[test]
fn real_idml_gem_fixtures_parse_and_round_trip() {
    for (name, bytes) in [
        (
            "article-1photo.idml",
            &include_bytes!("fixtures/idml/article-1photo.idml")[..],
        ),
        (
            "4-pages.idml",
            &include_bytes!("fixtures/idml/4-pages.idml")[..],
        ),
        (
            "interview.idml",
            &include_bytes!("fixtures/idml/interview.idml")[..],
        ),
        (
            "2articles-1photo.idml",
            &include_bytes!("fixtures/idml/2articles-1photo.idml")[..],
        ),
    ] {
        let parsed = parse_idml(bytes).unwrap_or_else(|err| panic!("{name} parses: {err}"));
        assert!(
            !parsed.content.body.is_empty(),
            "{name}: expected content blocks from IDML stories"
        );
        let exported = to_idml(&parsed.content, &parsed.layout_spec)
            .unwrap_or_else(|err| panic!("{name} exports: {err}"));
        let reparsed = parse_idml(&exported).unwrap_or_else(|err| panic!("{name} reparse: {err}"));
        assert!(
            !reparsed.content.body.is_empty(),
            "{name}: reparse lost content"
        );
    }
}
