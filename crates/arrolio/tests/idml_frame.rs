//! IDML frame-model mapping tests: package rules, importer/exporter
//! round-trip, real IDML fixtures, deterministic bytes, hostile input bounds
//! and IDML -> frame layout -> PDF rendering.

use arrolio::frame_document::Inline;
use arrolio::idml::IDML_MIMETYPE;
use arrolio::idml_frame::{parse_idml_frame, render_idml_frame_pdf, to_idml_frame};
use arrolio::zip::write_zip;

fn entry(name: &str, text: &str) -> (String, Vec<u8>) {
    (name.to_string(), text.as_bytes().to_vec())
}

const DESIGNMAP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1" Name="Frame Fixture.indd" Language="en">
  <idPkg:Graphic src="Resources/Graphic.xml" />
  <idPkg:Fonts src="Resources/Fonts.xml" />
  <idPkg:Styles src="Resources/Styles.xml" />
  <idPkg:Preferences src="Resources/Preferences.xml" />
  <Layer Self="layer-1" Name="Text" Visible="true" Locked="false" Printable="true" />
  <Condition Self="cond-1" Name="Print" Visible="true" Printable="true" />
  <idPkg:MasterSpread src="MasterSpreads/MasterSpread_master-1.xml" />
  <idPkg:Spread src="Spreads/Spread_spread-1.xml" />
  <idPkg:Story src="Stories/Story_story-1.xml" />
</Document>
"#;

const PREFERENCES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Preferences xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1">
  <DocumentPreference PageWidth="595.276" PageHeight="841.89" FacingPages="false" />
</idPkg:Preferences>
"#;

const GRAPHIC: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Graphic xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1">
  <Color Self="Color/Black" Name="Black" Model="Process" Space="CMYK" ColorValue="[0 0 0 100]" />
  <Color Self="Color/Red" Name="Red" Model="Process" Space="RGB" ColorValue="[255 0 0]" />
  <Swatch Self="Swatch/None" Name="None" />
  <Gradient Self="grad-1" Name="Warm" Type="Linear">
    <GradientStop StopColor="Color/Black" Location="0" Midpoint="50" />
    <GradientStop StopColor="Color/Red" Location="100" Midpoint="50" />
  </Gradient>
</idPkg:Graphic>
"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Styles xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1">
  <RootParagraphStyleGroup Self="ParagraphStyleGroup">
    <ParagraphStyle Self="ParagraphStyle/body" Name="Body" PointSize="11" Leading="13.2" Justification="LeftJustified" FillColor="Color/Black" Hyphenation="true" SpaceAfter="6">
      <Properties><AppliedFont type="string">Times New Roman</AppliedFont></Properties>
    </ParagraphStyle>
    <ParagraphStyle Self="ParagraphStyle/heading" Name="Heading" BasedOn="ParagraphStyle/body" PointSize="16" KeepWithNext="true" FontStyle="Bold">
      <Properties><AppliedFont type="string">Times New Roman</AppliedFont></Properties>
    </ParagraphStyle>
  </RootParagraphStyleGroup>
  <RootCharacterStyleGroup Self="CharacterStyleGroup">
    <CharacterStyle Self="CharacterStyle/emphasis" Name="Emphasis" Underline="true" FillColor="Color/Red" Tracking="-10" />
  </RootCharacterStyleGroup>
  <RootObjectStyleGroup Self="ObjectStyleGroup">
    <ObjectStyle Self="object-1" Name="Box" FillColor="Color/Black" StrokeColor="Color/Red" StrokeWeight="1" />
  </RootObjectStyleGroup>
  <RootTableStyleGroup Self="TableStyleGroup">
    <TableStyle Self="table-style-1" Name="Grid" HeaderRegionCellStyle="cell-1" BodyRegionCellStyle="cell-1" StrokeColor="Color/Black" TopBorderStrokeWeight="0.5" />
  </RootTableStyleGroup>
  <RootCellStyleGroup Self="CellStyleGroup">
    <CellStyle Self="cell-1" Name="Cell" FillColor="Color/Black" VerticalJustification="CenterAlign" TopInset="2" RightInset="3" BottomInset="4" LeftInset="5" />
  </RootCellStyleGroup>
</idPkg:Styles>
"#;

const SPREAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Spread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1">
  <Spread Self="spread-1" Name="Spread 1">
    <Page Self="page-1" Name="1" GeometricBounds="0 0 841.89 595.276">
      <MarginPreference Top="36" Bottom="36" Left="40" Right="40" ColumnCount="2" ColumnGutter="12" />
    </Page>
    <TextFrame Self="frame-1" ParentStory="story-1" PreviousTextFrame="n" NextTextFrame="frame-2" GeometricBounds="40 40 400 555" ItemTransform="1 0 0 1 0 0" ItemLayer="layer-1" FillColor="Color/Black" InsetSpacing="4 4 4 4" TextColumnCount="1" />
    <TextFrame Self="frame-2" ParentStory="story-1" PreviousTextFrame="frame-1" NextTextFrame="n" GeometricBounds="420 40 800 555" ItemTransform="1 0 0 1 0 0" ItemLayer="layer-1" />
    <Rectangle Self="shape-1" GeometricBounds="100 100 200 300" ItemLayer="layer-1" FillColor="Color/Red" StrokeColor="Color/Black" StrokeWeight="2">
      <Properties><PathGeometry><GeometryPathType PathOpen="false"><PathPointArray><PathPointType Anchor="100 100" /><PathPointType Anchor="100 300" /><PathPointType Anchor="200 300" /></PathPointArray></GeometryPathType></PathGeometry></Properties>
    </Rectangle>
    <GraphicLine Self="line-1" GeometricBounds="300 50 300 550" StrokeColor="Color/Black" StrokeWeight="1">
      <Properties><PathGeometry><GeometryPathType><PathPointArray><PathPointType Anchor="50 300" /><PathPointType Anchor="550 300" /></PathPointArray></GeometryPathType></PathGeometry></Properties>
    </GraphicLine>
    <Image Self="image-1" GeometricBounds="500 50 650 250" ImageTypeName="file:///tmp/logo.png" Alt="Logo" />
    <Group Self="group-1" ItemLayer="layer-1">
      <Rectangle Self="shape-2" GeometricBounds="600 300 650 350" FillColor="Color/Black" />
    </Group>
  </Spread>
</idPkg:Spread>
"#;

const MASTER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:MasterSpread xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1">
  <MasterSpread Self="master-1" Name="A-Master">
    <Page Self="parent-page-1" Name="A" GeometricBounds="0 0 841.89 595.276" />
    <Rectangle Self="parent-shape-1" GeometricBounds="0 0 20 20" />
  </MasterSpread>
</idPkg:MasterSpread>
"#;

const STORY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<idPkg:Story xmlns:idPkg="http://ns.adobe.com/AdobeInDesign/idml/1.0/packaging" DOMVersion="15.1">
  <Story Self="story-1">
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/heading">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/emphasis"><Content>Title</Content></CharacterStyleRange>
    </ParagraphStyleRange>
    <ParagraphStyleRange AppliedParagraphStyle="ParagraphStyle/body">
      <CharacterStyleRange AppliedCharacterStyle="CharacterStyle/emphasis"><Content>Hello </Content></CharacterStyleRange>
      <CharacterStyleRange><Br /><Content>world</Content></CharacterStyleRange>
      <CharacterStyleRange><Note Self="note-1" Marker="1"><ParagraphStyleRange><CharacterStyleRange><Content>Footnote text</Content></CharacterStyleRange></ParagraphStyleRange></Note></CharacterStyleRange>
      <CharacterStyleRange><HyperlinkTextSource Self="hl-1" Source="https://example.org"><Content>link</Content></HyperlinkTextSource></CharacterStyleRange>
      <CharacterStyleRange><Table Self="table-1" HeaderRowCount="1" FooterRowCount="0" ColumnCount="2">
        <Column Name="0" SingleColumnWidth="100" /><Column Name="1" SingleColumnWidth="150" />
        <Cell Self="cell-r0c0" Name="0:0"><ParagraphStyleRange><CharacterStyleRange><Content>H1</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
        <Cell Self="cell-r0c1" Name="0:1"><ParagraphStyleRange><CharacterStyleRange><Content>H2</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
        <Cell Self="cell-r1c0" Name="1:0"><ParagraphStyleRange><CharacterStyleRange><Content>A1</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
        <Cell Self="cell-r1c1" Name="1:1"><ParagraphStyleRange><CharacterStyleRange><Content>A2</Content></CharacterStyleRange></ParagraphStyleRange></Cell>
      </Table></CharacterStyleRange>
    </ParagraphStyleRange>
  </Story>
</idPkg:Story>
"#;

fn fixture_package() -> Vec<u8> {
    let entries = vec![
        ("mimetype".to_string(), IDML_MIMETYPE.as_bytes().to_vec()),
        entry(
            "META-INF/container.xml",
            r#"<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="designmap.xml" media-type="application/vnd.adobe.indesign-idml-package+xml"/></rootfiles></container>"#,
        ),
        entry("designmap.xml", DESIGNMAP),
        entry("Resources/Preferences.xml", PREFERENCES),
        entry("Resources/Graphic.xml", &GRAPHIC),
        entry("Resources/Styles.xml", STYLES),
        entry("Spreads/Spread_spread-1.xml", SPREAD),
        entry("MasterSpreads/MasterSpread_master-1.xml", MASTER),
        entry("Stories/Story_story-1.xml", STORY),
    ];
    write_zip(&entries).expect("fixture ZIP")
}

#[test]
fn parses_frame_document_with_styles_items_stories_notes_tables_and_links() {
    let parsed = parse_idml_frame(&fixture_package()).expect("frame IDML parses");
    let document = &parsed.frame_document;
    assert_eq!(document.metadata.title.as_deref(), Some("Frame Fixture"));
    assert_eq!(document.metadata.language.as_deref(), Some("en"));
    assert_eq!(document.preferences.page_width, 595.276);
    assert_eq!(document.layers.len(), 1);
    assert_eq!(document.conditions.len(), 1);
    assert_eq!(document.swatches.len(), 3);
    assert_eq!(document.gradients.len(), 1);
    assert_eq!(document.paragraph_styles.len(), 2);
    assert_eq!(document.character_styles.len(), 1);
    assert_eq!(document.object_styles.len(), 1);
    assert_eq!(document.table_styles.len(), 1);
    assert_eq!(document.cell_styles.len(), 1);
    let heading = document
        .paragraph_styles
        .iter()
        .find(|style| style.id == "ParagraphStyle/heading")
        .expect("heading style");
    assert_eq!(heading.based_on.as_deref(), Some("ParagraphStyle/body"));
    assert_eq!(heading.point_size, Some(16.0));
    assert_eq!(heading.font_family.as_deref(), Some("Times New Roman"));
    assert_eq!(document.spreads.len(), 1);
    let spread = &document.spreads[0];
    assert_eq!(spread.pages.len(), 1);
    assert_eq!(spread.pages[0].margins.columns, 2);
    assert_eq!(spread.items.len(), 6);
    let first_frame = spread
        .items
        .iter()
        .find(|item| item.id() == "frame-1")
        .expect("first frame");
    match first_frame {
        arrolio::frame_document::PageItem::TextFrame {
            story_id,
            previous_frame,
            next_frame,
            inset,
            ..
        } => {
            assert_eq!(story_id.as_deref(), Some("story-1"));
            assert_eq!(previous_frame.as_deref(), None);
            assert_eq!(next_frame.as_deref(), Some("frame-2"));
            assert_eq!(*inset, Some([4.0, 4.0, 4.0, 4.0]));
        }
        other => panic!("expected text frame, got {other:?}"),
    }
    assert_eq!(document.parent_spreads.len(), 1);
    assert_eq!(document.parent_spreads[0].pages.len(), 1);
    assert_eq!(document.stories.len(), 1);
    let story = &document.stories[0];
    assert_eq!(story.id, "story-1");
    assert_eq!(story.paragraphs.len(), 2);
    assert_eq!(story.paragraphs[1].inlines.len(), 6);
    assert!(matches!(story.paragraphs[1].inlines[1], Inline::Break));
    assert!(story.paragraphs[1]
        .inlines
        .iter()
        .any(|inline| matches!(inline, Inline::NoteRef(_))));
    assert_eq!(story.notes.len(), 1);
    assert_eq!(story.notes[0].marker.as_deref(), Some("1"));
    assert!(story.paragraphs[1].inlines.iter().any(
        |inline| matches!(inline, Inline::Hyperlink { href, .. } if href == "https://example.org")
    ));
    let table = story.paragraphs[1]
        .inlines
        .iter()
        .find_map(|inline| match inline {
            Inline::Table(table) => Some(table),
            _ => None,
        })
        .expect("table inline");
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.column_widths, vec![100.0, 150.0]);
    assert_eq!(table.rows[0].cells.len(), 2);
    assert_eq!(
        table.rows[0].row_type,
        arrolio::frame_document::TableRowType::Header
    );
}

#[test]
fn exports_deterministic_package_with_mimetype_first_stored_and_roundtrips() {
    let parsed = parse_idml_frame(&fixture_package()).expect("parses");
    let first = to_idml_frame(&parsed.frame_document).expect("exports");
    let second = to_idml_frame(&parsed.frame_document).expect("exports again");
    assert_eq!(first, second, "deterministic package bytes");
    assert_eq!(&first[..4], b"PK\x03\x04");
    let name_len = u16::from_le_bytes([first[26], first[27]]) as usize;
    let extra_len = u16::from_le_bytes([first[28], first[29]]) as usize;
    let method = u16::from_le_bytes([first[8], first[9]]);
    assert_eq!(method, 0, "mimetype stored");
    assert_eq!(extra_len, 0, "mimetype no extra fields");
    let name = std::str::from_utf8(&first[30..30 + name_len]).unwrap();
    assert_eq!(name, "mimetype");
    let data_start = 30 + name_len;
    assert_eq!(
        &first[data_start..data_start + IDML_MIMETYPE.len()],
        IDML_MIMETYPE.as_bytes()
    );

    let reparsed = parse_idml_frame(&first).expect("reparse exported package");
    let before = &parsed.frame_document;
    let after = &reparsed.frame_document;
    assert_eq!(before.metadata, after.metadata);
    assert_eq!(before.layers, after.layers);
    assert_eq!(before.conditions, after.conditions);
    assert_eq!(before.swatches, after.swatches);
    assert_eq!(before.gradients, after.gradients);
    assert_eq!(before.paragraph_styles, after.paragraph_styles);
    assert_eq!(before.character_styles, after.character_styles);
    assert_eq!(before.object_styles, after.object_styles);
    assert_eq!(before.table_styles, after.table_styles);
    assert_eq!(before.cell_styles, after.cell_styles);
    assert_eq!(before.parent_spreads, after.parent_spreads);
    assert_eq!(before.spreads, after.spreads);
    assert_eq!(before.stories, after.stories);
}

#[test]
fn renders_idml_through_frame_layout_to_deterministic_pdf() {
    let package = fixture_package();
    let first = render_idml_frame_pdf(&package).expect("renders");
    assert!(first.bytes.starts_with(b"%PDF-"));
    assert_eq!(first.psm.pages.len(), first.pps.len());
    assert!(!first.story_paragraph_count_is_zero());
    let second = render_idml_frame_pdf(&package).expect("renders again");
    assert_eq!(first.bytes, second.bytes, "deterministic PDF bytes");
}

trait RenderDebugExt {
    fn story_paragraph_count_is_zero(&self) -> bool;
}

impl RenderDebugExt for arrolio::idml_frame::IdmlFrameRender {
    fn story_paragraph_count_is_zero(&self) -> bool {
        self.frame_document
            .stories
            .first()
            .is_none_or(|story| story.paragraphs.is_empty())
    }
}

#[test]
fn real_idml_fixtures_parse_export_and_reparse_deterministically() {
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
        let parsed =
            parse_idml_frame(bytes).unwrap_or_else(|error| panic!("{name} frame parse: {error}"));
        assert!(
            !parsed.frame_document.stories.is_empty(),
            "{name}: expected stories"
        );
        assert!(
            !parsed.frame_document.spreads.is_empty(),
            "{name}: expected spreads"
        );
        let exported = to_idml_frame(&parsed.frame_document)
            .unwrap_or_else(|error| panic!("{name} frame export: {error}"));
        let exported_again = to_idml_frame(&parsed.frame_document).expect("export repeat");
        assert_eq!(exported, exported_again, "{name}: deterministic export");
        let reparsed = parse_idml_frame(&exported)
            .unwrap_or_else(|error| panic!("{name} frame reparse: {error}"));
        assert!(
            !reparsed.frame_document.stories.is_empty(),
            "{name}: stories survive"
        );
        assert!(
            !reparsed.frame_document.spreads.is_empty(),
            "{name}: spreads survive"
        );
    }
}

#[test]
fn hostile_and_malformed_packages_fail_cleanly_with_typed_errors_or_diagnostics() {
    assert!(parse_idml_frame(b"not a zip").is_err());
    let missing = write_zip(&[entry("designmap.xml", DESIGNMAP)]).unwrap();
    assert!(parse_idml_frame(&missing).is_err());
    let wrong = write_zip(&[
        ("mimetype".to_string(), b"application/zip".to_vec()),
        entry("designmap.xml", DESIGNMAP),
    ])
    .unwrap();
    assert!(parse_idml_frame(&wrong).is_err());

    let malformed = write_zip(&[
        ("mimetype".to_string(), IDML_MIMETYPE.as_bytes().to_vec()),
        entry(
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="designmap.xml"/></rootfiles></container>"#,
        ),
        entry("designmap.xml", DESIGNMAP),
        entry("Stories/Story_story-1.xml", "<Story><broken"),
    ])
    .unwrap();
    let parsed = parse_idml_frame(&malformed).expect("malformed parts are diagnostics");
    assert!(parsed
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == "ARO-IDML-005"));
}
