#[path = "common/schema.rs"]
mod schema;

use serde_json::Value;

use arrolio::common::{
    Alignment, BreakValue, DecorationKind, Direction, FontStyle, FontWeight, Indent, Length,
    WritingMode,
};
use arrolio::flowables::{Flowable, ListKind, ListMarker};
use arrolio::fo::{compile, FoCompile};
use arrolio::layoutspec::{Flow, Margins, PageSize, PageSizeName, StreamTarget};
use arrolio::psm::DocumentInfo;
use arrolio::table::VerticalAlign;

fn mm() -> f64 {
    2.83464567
}

fn validate_layout(compiled: &FoCompile) {
    let value = serde_json::to_value(&compiled.layout_spec).expect("layoutspec serializes");
    schema::validate("layoutspec", &value).expect("layoutspec validates against schema");
}

fn text_flowable(flowable: &Flowable) -> &arrolio::flowables::TextFlowable {
    match flowable {
        Flowable::Text(text) => text,
        other => panic!("expected text flowable, got {other:?}"),
    }
}

fn joined_text(flowable: &Flowable) -> String {
    text_flowable(flowable)
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect()
}

const PAGE_MASTER_XML: &str = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="Odd" size="A4" margin="15mm"
        bleed="3mm" marks="crop cross">
      <fo:region-body margin-top="10mm" column-count="2" column-gap="6mm" display-align="center"/>
      <fo:region-before extent="12mm" display-align="bottom" precedence="true"/>
      <fo:region-after extent="8mm"/>
      <fo:region-start extent="5mm"/>
    </fo:simple-page-master>
    <fo:simple-page-master master-name="Even" page-width="210mm" page-height="297mm" margin="12mm">
      <fo:region-body/>
    </fo:simple-page-master>
    <fo:page-sequence-master master-name="Book">
      <fo:single-page-master-reference master-reference="Odd"/>
      <fo:repeatable-page-master-alternatives>
        <fo:conditional-page-master-reference master-reference="Odd" odd-or-even="odd"/>
        <fo:conditional-page-master-reference master-reference="Even" odd-or-even="even"/>
      </fo:repeatable-page-master-alternatives>
    </fo:page-sequence-master>
    <fo:page-sequence-master master-name="Repeat">
      <fo:repeatable-page-master-reference master-reference="Even" maximum-repeats="3"/>
    </fo:page-sequence-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="Book">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Body</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;

#[test]
fn page_masters_alternatives_bleed_marks_and_regions() {
    let compiled = compile(PAGE_MASTER_XML).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );

    let odd = compiled
        .layout_spec
        .page_masters
        .get("Odd")
        .expect("Odd master");
    assert_eq!(odd.size, PageSize::Named(PageSizeName::A4));
    match &odd.bleed {
        Some(Margins::Single(Length::Float(value))) => {
            assert!((value - 3.0 * mm()).abs() < 0.01);
        }
        other => panic!("expected single bleed, got {other:?}"),
    }
    let geometry = odd.geometry("Odd");
    assert!((geometry.margins.top - 25.0 * mm()).abs() < 0.01);
    let before = odd.regions.get("before").expect("before region");
    assert_eq!(before.alignment, Some(Alignment::Bottom));
    let body = odd.regions.get("body").expect("body region");
    assert_eq!(body.alignment, Some(Alignment::Center));
    let columns = odd.columns.as_ref().expect("columns");
    assert_eq!(columns.count, 2);
    match columns.gap.as_ref() {
        Some(Length::Float(gap)) => assert!((gap - 6.0 * mm()).abs() < 0.01),
        other => panic!("expected column gap, got {other:?}"),
    }

    let even = compiled
        .layout_spec
        .page_masters
        .get("Even")
        .expect("Even master");
    match &even.size {
        PageSize::Custom(size) => {
            assert!((size.width - 210.0 * mm()).abs() < 0.01);
            assert!((size.height - 297.0 * mm()).abs() < 0.01);
        }
        other => panic!("expected custom size, got {other:?}"),
    }

    // Page-sequence-master derives pseudo masters from the referenced simple masters.
    assert!(compiled.layout_spec.page_masters.contains_key("Book:first"));
    assert!(compiled.layout_spec.page_masters.contains_key("Book:right"));
    assert!(compiled.layout_spec.page_masters.contains_key("Book:left"));
    assert_eq!(
        compiled.layout_spec.page_masters["Book:left"].size,
        even.size
    );
    assert_eq!(compiled.layout_spec.page_masters["Repeat"].size, even.size);
    assert_eq!(compiled.default_page_master, "Odd");

    let generated = compiled.layout_spec.generated.as_ref().expect("generated");
    let marks = generated
        .extra
        .get("page_marks")
        .and_then(Value::as_object)
        .expect("page_marks");
    assert_eq!(
        marks["Odd"],
        Value::Array(vec![
            Value::String("crop".to_string()),
            Value::String("cross".to_string())
        ])
    );
    let precedence = generated
        .extra
        .get("region_precedence")
        .and_then(Value::as_object)
        .expect("region_precedence");
    assert_eq!(precedence["Odd"]["before"], Value::Bool(true));
    let sequence = generated
        .extra
        .get("page_master_sequence")
        .and_then(Value::as_object)
        .expect("page_master_sequence");
    assert_eq!(
        sequence["Book"].as_array().map(Vec::len),
        Some(3),
        "single + two conditionals recorded"
    );
    assert_eq!(sequence["Repeat"][0]["maximum_repeats"], Value::from(3));
    validate_layout(&compiled);
}

#[test]
fn page_sequence_master_diagnoses_unrepresentable_conditions() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
    <fo:page-sequence-master master-name="Seq">
      <fo:repeatable-page-master-alternatives>
        <fo:conditional-page-master-reference master-reference="A4" page-position="last"/>
        <fo:conditional-page-master-reference master-reference="A4" blank-or-not-blank="blank"/>
        <fo:conditional-page-master-reference master-reference="Missing" odd-or-even="odd"/>
      </fo:repeatable-page-master-alternatives>
    </fo:page-sequence-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="Seq">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Body</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    let messages: Vec<&str> = compiled
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(compiled.diagnostics.len(), 2, "{messages:?}");
    assert!(compiled
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.code == "ARO-FO-002"));
    assert!(messages
        .iter()
        .any(|message| message.contains("page-position=\"last\"")));
    assert!(messages.iter().any(|message| message.contains("Missing")));
    validate_layout(&compiled);
}

#[test]
fn static_content_templates_title_citations_and_bookmarks() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
      <fo:region-before extent="10mm"/>
      <fo:region-after extent="10mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4" initial-page-number="5" language="en">
    <fo:title>Sample Book</fo:title>
    <fo:static-content flow-name="xsl-region-before">
      <fo:block text-align="center">Chapter <fo:page-number/></fo:block>
    </fo:static-content>
    <fo:static-content flow-name="xsl-region-after">
      <fo:block text-align="right">Page <fo:page-number/></fo:block>
    </fo:static-content>
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="intro">See page <fo:page-number-citation ref-id="target-1"/> and <fo:page-number-citation-last ref-id="target-1"/>.</fo:block>
      <fo:bookmark internal-destination="intro">
        <fo:bookmark-title>Introduction</fo:bookmark-title>
      </fo:bookmark>
      <fo:block id="target-1">Target</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );

    let sequence = match &compiled.flowables[0] {
        Flowable::PageSequence(sequence) => sequence,
        other => panic!("expected page sequence, got {other:?}"),
    };
    assert_eq!(sequence.role, "A4");
    assert_eq!(sequence.header_template.as_deref(), Some("Chapter %d"));
    assert_eq!(sequence.footer_template.as_deref(), Some("Page %d"));
    assert_eq!(sequence.header_align, Some(Alignment::Center));
    assert_eq!(sequence.footer_align, Alignment::Right);
    assert_eq!(sequence.initial_page_number, Some(5));

    let publication = compiled
        .layout_spec
        .publication
        .as_ref()
        .expect("publication");
    assert_eq!(publication.title.as_deref(), Some("Sample Book"));
    assert_eq!(publication.languages, Some(vec!["en".to_string()]));

    let streams = compiled.layout_spec.streams.as_ref().expect("streams");
    assert!(streams.iter().any(|stream| {
        stream.flow == Flow::Running("xsl-region-before".to_string())
            && stream.target == StreamTarget::Name("before".to_string())
    }));
    assert!(streams.iter().any(|stream| {
        stream.flow == Flow::Running("xsl-region-after".to_string())
            && stream.target == StreamTarget::Name("after".to_string())
    }));
    assert!(streams.iter().any(|stream| {
        stream.flow == Flow::Body && stream.target == StreamTarget::Name("body".to_string())
    }));

    let generated = compiled.layout_spec.generated.as_ref().expect("generated");
    let static_content = generated
        .extra
        .get("static_content")
        .and_then(Value::as_object)
        .expect("static_content");
    assert_eq!(
        static_content["xsl-region-before"]["text"],
        Value::String("Chapter %d".to_string())
    );
    let targets = generated.targets.as_ref().expect("targets");
    let citation = targets
        .iter()
        .find(|target| target.name == "target-1")
        .expect("citation target");
    assert_eq!(
        citation.extra.get("fo_kind").and_then(Value::as_str),
        Some("page-number-citation")
    );
    let last = targets
        .iter()
        .find(|target| target.name == "target-1:last")
        .expect("last citation target");
    assert_eq!(
        last.extra.get("fo_kind").and_then(Value::as_str),
        Some("page-number-citation-last")
    );
    let bookmarks = generated.bookmarks.as_ref().expect("bookmarks");
    assert_eq!(bookmarks.len(), 1);
    assert_eq!(bookmarks[0].selector.to_string(), "intro");
    assert_eq!(bookmarks[0].label.as_deref(), Some("Introduction"));
    assert_eq!(bookmarks[0].level, Some(1));

    let intro = text_flowable(&compiled.flowables[1]);
    assert_eq!(intro.anchor_id.as_deref(), Some("intro"));
    let intro_text: String = intro.runs.iter().map(|run| run.text.as_str()).collect();
    assert!(
        intro_text.contains("{{page-number-citation:target-1}}"),
        "{intro_text}"
    );
    assert!(
        intro_text.contains("{{page-number-citation-last:target-1}}"),
        "{intro_text}"
    );
    let target = text_flowable(&compiled.flowables[2]);
    assert_eq!(target.anchor_id.as_deref(), Some("target-1"));
    validate_layout(&compiled);
}

const STYLED_BLOCK_XML: &str = r##"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="para" font-family="Times-Roman" font-size="11pt" color="#111"
          background-color="#eee" font-weight="bold" font-style="italic" text-align="justify"
          text-decoration="underline line-through" text-transform="uppercase"
          writing-mode="tb-rl" line-height="1.5" text-indent="12pt" keep-together="always"
          keep-with-next="always" keep-with-previous="always" break-before="page"
          break-after="column" widows="3" orphans="2" space-before="6pt"
          space-after.minimum="2pt" space-after.optimum="4pt"
          space-after.conditionality="retain" margin-left="5pt" margin-right="7pt"
          border-top="1pt solid black" padding="2pt" vertical-align="middle"
          alignment-baseline="central">
        Lead <fo:inline font-size="8pt" color="red" font-weight="bold" font-style="italic"
            text-decoration="overline" baseline-shift="super">up</fo:inline>
        <fo:basic-link internal-destination="target-1">link</fo:basic-link>
        <fo:basic-link external-destination="url('https://example.org/x')">ext</fo:basic-link>
      </fo:block>
      <fo:block id="target-1">Target</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"##;

#[test]
fn inline_runs_links_and_style_properties() {
    let compiled = compile(STYLED_BLOCK_XML).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );
    let first = text_flowable(&compiled.flowables[1]);
    assert_eq!(first.style.font_name, "Times-Roman");
    assert_eq!(first.style.font_size, 11.0);
    assert_eq!(first.style.align, Alignment::Justify);
    assert!((first.style.margin_top - 6.0).abs() < 0.01);
    assert!((first.style.margin_bottom - 4.0).abs() < 0.01);
    assert!((first.style.margin_left - 5.0).abs() < 0.01);
    assert_eq!(first.style.widows, 3);
    assert!(first.style.keep_together);
    assert!(first.style.keep_with_next);
    assert!(first.style.page_break_before);
    assert!(!first.style.page_break_after);
    assert!((first.style.line_spacing - 1.5).abs() < 0.01);
    assert!(first.style.underline);

    let joined: String = first.runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(joined, "LEAD UP LINK EXT");
    let up = first
        .runs
        .iter()
        .find(|run| run.text == "UP")
        .expect("inline run");
    assert_eq!(up.font_size, 8.0);
    assert_eq!(up.font.as_deref(), Some("Times-Roman"));
    assert_eq!(up.fill_color.as_deref(), Some("red"));
    assert!(up.overline);
    assert_eq!(
        up.baseline_shift,
        Some(arrolio::textlayout::BaselineShift::Sup)
    );
    let link = first
        .runs
        .iter()
        .find(|run| run.text == "LINK")
        .expect("link run");
    assert_eq!(link.href.as_deref(), Some("#target-1"));
    let external = first
        .runs
        .iter()
        .find(|run| run.text == "EXT")
        .expect("external run");
    assert_eq!(external.href.as_deref(), Some("https://example.org/x"));

    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    let style = styles.get("para").expect("para style");
    assert_eq!(style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(style.color.as_deref(), Some("#111"));
    assert_eq!(style.background_color.as_deref(), Some("#eee"));
    assert_eq!(
        style.font_weight,
        Some(FontWeight::Name("bold".to_string()))
    );
    assert_eq!(style.font_style, Some(FontStyle::Italic));
    assert_eq!(style.decoration, Some(DecorationKind::Underline));
    assert_eq!(style.writing_mode, Some(WritingMode::TbRl));
    assert_eq!(style.indent, Some(Indent::Length(Length::Float(12.0))));
    let breaks = style.breaks.as_ref().expect("breaks");
    assert_eq!(breaks.before, Some(BreakValue::Page));
    assert_eq!(breaks.after, Some(BreakValue::Column));
    let keep = style.keep.as_ref().expect("keep");
    assert_eq!(keep.with_next, Some(true));
    assert_eq!(keep.together, Some(true));
    assert_eq!(keep.widows, Some(3));
    assert_eq!(keep.orphans, Some(2));
    let space = style.space.as_ref().expect("space");
    assert_eq!(space.before, Some(Length::Float(6.0)));
    assert_eq!(space.after, Some(Length::Float(4.0)));
    assert_eq!(
        style.extra["border_top"],
        Value::String("1pt solid black".to_string())
    );
    assert_eq!(style.extra["padding"], Value::String("2pt".to_string()));
    assert_eq!(
        style.extra["text_transform"],
        Value::String("uppercase".to_string())
    );
    assert_eq!(
        style.extra["vertical_align"],
        Value::String("middle".to_string())
    );
    assert_eq!(
        style.extra["alignment_baseline"],
        Value::String("central".to_string())
    );
    assert_eq!(style.extra["keep_with_previous"], Value::Bool(true));
    assert_eq!(style.extra["margin_right"].as_f64(), Some(7.0));
    assert_eq!(
        style.extra["text_decoration_line_through"],
        Value::Bool(true)
    );
    assert_eq!(
        style.extra["space_after_conditionality"],
        Value::String("retain".to_string())
    );
    assert_eq!(
        style.extra["space_after_minimum"],
        Value::String("2pt".to_string())
    );

    let rules = compiled.layout_spec.rules.as_ref().expect("rules");
    assert!(rules
        .iter()
        .any(|rule| rule.selector.to_string() == "para" && rule.style == *style));

    let inline_style_exists = styles.values().any(|candidate| {
        candidate.size == Some(Length::Float(8.0))
            && candidate.font_weight == Some(FontWeight::Name("bold".to_string()))
            && candidate.font_style == Some(FontStyle::Italic)
    });
    assert!(inline_style_exists, "inline style recorded in styles map");
    let target = text_flowable(&compiled.flowables[2]);
    assert_eq!(target.anchor_id.as_deref(), Some("target-1"));
    validate_layout(&compiled);
}

#[test]
fn initial_property_set_styles_first_line_separately() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="ips" font-weight="bold">
        <fo:initial-property-set font-family="Times-Bold" font-size="9pt" color="blue"/>Chapter
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );
    let text = text_flowable(&compiled.flowables[1]);
    let joined: String = text.runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(joined, "Chapter");
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    let style = styles.get("ips").expect("ips style");
    assert_eq!(
        style.font_weight,
        Some(FontWeight::Name("bold".to_string()))
    );
    let initial = style
        .extra
        .get("initial_property_set")
        .and_then(Value::as_object)
        .expect("initial_property_set");
    assert_eq!(
        initial["font_family"],
        Value::String("Times-Bold".to_string())
    );
    assert_eq!(initial["font_size"].as_f64(), Some(9.0));
    assert_eq!(initial["color"], Value::String("blue".to_string()));
    validate_layout(&compiled);
}

#[test]
fn footnotes_leaders_markers_and_retrieval() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
      <fo:region-before extent="10mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:static-content flow-name="xsl-region-before">
      <fo:block><fo:retrieve-marker retrieve-class-name="section"/></fo:block>
    </fo:static-content>
    <fo:flow flow-name="xsl-region-body">
      <fo:block id="fn-block">
        Text<fo:footnote id="fn1"><fo:inline font-size="7pt">1</fo:inline>
          <fo:footnote-body>
            <fo:block>First note.</fo:block>
            <fo:block>Second para.</fo:block>
          </fo:footnote-body>
        </fo:footnote> tail
      </fo:block>
      <fo:block>Leader <fo:leader leader-pattern="dots" leader-length="24pt"/> end</fo:block>
      <fo:block><fo:marker marker-class-name="section">Alpha</fo:marker>Heading</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );

    let sequence = match &compiled.flowables[0] {
        Flowable::PageSequence(sequence) => sequence,
        other => panic!("expected page sequence, got {other:?}"),
    };
    assert_eq!(
        sequence.header_template.as_deref(),
        Some("{{retrieve-marker:section}}")
    );

    let marker = match &compiled.flowables[1] {
        Flowable::FootnoteMarker(marker) => marker,
        other => panic!("expected footnote marker, got {other:?}"),
    };
    assert_eq!(marker.footnote.marker, "1");
    assert_eq!(marker.footnote.body, vec!["First note.", "Second para."]);
    assert_eq!(marker.footnote.id.as_deref(), Some("fn1"));

    let footnote_block = text_flowable(&compiled.flowables[2]);
    assert_eq!(footnote_block.anchor_id.as_deref(), Some("fn-block"));
    let text: String = footnote_block
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(text, "Text1 tail");
    let marker_run = footnote_block
        .runs
        .iter()
        .find(|run| run.text == "1")
        .expect("footnote marker run");
    assert_eq!(marker_run.font_size, 7.0);
    assert_eq!(
        marker_run.baseline_shift,
        Some(arrolio::textlayout::BaselineShift::Sup)
    );

    let leader_block = text_flowable(&compiled.flowables[3]);
    let leader_text: String = leader_block
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(leader_text, "Leader .... end");

    let heading_block = text_flowable(&compiled.flowables[4]);
    let heading_text: String = heading_block
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(heading_text, "Heading");

    let generated = compiled.layout_spec.generated.as_ref().expect("generated");
    let markers = generated
        .extra
        .get("markers")
        .and_then(Value::as_object)
        .expect("markers");
    assert_eq!(markers["section"], Value::String("Alpha".to_string()));
    validate_layout(&compiled);
}

#[test]
fn list_blocks_compile_to_list_flowables() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:list-block id="list" provisional-distance-between-starts="18pt"
          provisional-label-separation="4pt" start-indent="10pt" space-before="6pt">
        <fo:list-item>
          <fo:list-item-label><fo:block>1.</fo:block></fo:list-item-label>
          <fo:list-item-body>
            <fo:block>First</fo:block>
            <fo:block>Second</fo:block>
          </fo:list-item-body>
        </fo:list-item>
        <fo:list-item>
          <fo:list-item-label><fo:block>2.</fo:block></fo:list-item-label>
          <fo:list-item-body><fo:block>Third</fo:block></fo:list-item-body>
        </fo:list-item>
      </fo:list-block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );
    let list = match &compiled.flowables[1] {
        Flowable::List(list) => list,
        other => panic!("expected list flowable, got {other:?}"),
    };
    assert_eq!(list.kind, ListKind::Ordered);
    assert_eq!(list.items.len(), 2);
    assert!(matches!(list.items[0].marker, ListMarker::Text(ref text) if text == "1."));
    assert_eq!(list.items[0].body.len(), 2);
    assert_eq!(joined_text(&list.items[0].body[0]), "First");
    assert_eq!(joined_text(&list.items[0].body[1]), "Second");
    assert_eq!(joined_text(&list.items[1].body[0]), "Third");
    assert!((list.marker_width - 18.0).abs() < 0.01);
    assert!((list.body_indent - 4.0).abs() < 0.01);
    assert!((list.style.margin_top - 6.0).abs() < 0.01);
    assert!((list.style.margin_left - 10.0).abs() < 0.01);
    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    assert!(styles.contains_key("list"));
    validate_layout(&compiled);
}

#[test]
fn tables_compile_with_spans_headers_widths_and_cell_styles() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:table id="tbl" space-before="4pt">
        <fo:table-column column-width="100pt"/>
        <fo:table-column column-width="200pt"/>
        <fo:table-header>
          <fo:table-row>
            <fo:table-cell number-columns-spanned="2">
              <fo:block>Header</fo:block>
            </fo:table-cell>
          </fo:table-row>
        </fo:table-header>
        <fo:table-body>
          <fo:table-row height="14pt">
            <fo:table-cell text-align="right" display-align="bottom" padding="2pt">
              <fo:block>A1</fo:block>
              <fo:block>A2</fo:block>
            </fo:table-cell>
            <fo:table-cell number-columns-spanned="1">
              <fo:block>B1</fo:block>
            </fo:table-cell>
          </fo:table-row>
        </fo:table-body>
      </fo:table>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );
    let flowable = match &compiled.flowables[1] {
        Flowable::Table(flowable) => flowable,
        other => panic!("expected table flowable, got {other:?}"),
    };
    let table = &flowable.table;
    assert_eq!(table.id.as_deref(), Some("tbl"));
    assert_eq!(table.header.len(), 1);
    assert_eq!(table.body.len(), 1);
    assert_eq!(table.header[0].cells[0].colspan, 2);
    assert_eq!(table.header[0].cells[0].text_content(), "Header");
    let first_cell = &table.body[0].cells[0];
    assert_eq!(first_cell.paragraphs, vec!["A1", "A2"]);
    assert_eq!(first_cell.align, Some(Alignment::Right));
    assert_eq!(first_cell.valign, Some(VerticalAlign::Bottom));
    assert!((table.body[0].min_height - 14.0).abs() < 0.01);
    assert_eq!(table.column_widths, Some(vec![100.0, 200.0]));
    assert!((flowable.style.margin_top - 4.0).abs() < 0.01);

    let styles = compiled.layout_spec.styles.as_ref().expect("styles");
    let cell_style = styles
        .get(&first_cell.style_id)
        .expect("cell style registered");
    assert_eq!(
        cell_style.extra["padding"],
        Value::String("2pt".to_string())
    );
    assert_eq!(cell_style.align, Some(Alignment::Right));
    assert!(styles.contains_key("tbl"));
    validate_layout(&compiled);
}

#[test]
fn images_and_block_containers_compile_to_flowables() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block-container position="absolute" top="10pt" left="20pt"
          width="100pt" height="50pt">
        <fo:block>Abs</fo:block>
      </fo:block-container>
      <fo:block-container>
        <fo:block>Flow1</fo:block>
        <fo:block>Flow2</fo:block>
      </fo:block-container>
      <fo:external-graphic src="images/logo.png" width="72pt" height="36pt"
          alt-text="Logo"/>
      <fo:block>
        <fo:external-graphic src="images/inline.png" width="50pt"/>
      </fo:block>
      <fo:block>
        <fo:instream-foreign-object content-width="40pt" content-height="20pt">
          <svg width="10pt" height="5pt"/>
        </fo:instream-foreign-object>
      </fo:block>
      <fo:block>
        <fo:instream-foreign-object content-width="197mm" content-height="2.75mm"
            scaling="non-uniform">
          <svg viewBox="0 0 80 40"/>
        </fo:instream-foreign-object>
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    assert!(
        compiled.diagnostics.is_empty(),
        "{:?}",
        compiled.diagnostics
    );

    let positioned = match &compiled.flowables[1] {
        Flowable::PositionedBlock(block) => block,
        other => panic!("expected positioned block, got {other:?}"),
    };
    assert_eq!(positioned.children.len(), 1);
    assert!((positioned.top - 10.0).abs() < 0.01);
    assert!((positioned.left - 20.0).abs() < 0.01);
    assert!((positioned.width - 100.0).abs() < 0.01);
    assert!((positioned.height_value - 50.0).abs() < 0.01);
    assert_eq!(joined_text(&positioned.children[0]), "Abs");

    let group = match &compiled.flowables[2] {
        Flowable::Group(group) => group,
        other => panic!("expected group flowable, got {other:?}"),
    };
    assert_eq!(group.parts.len(), 2);
    assert!(!group.keep_together);
    assert_eq!(joined_text(&group.parts[0]), "Flow1");
    assert_eq!(joined_text(&group.parts[1]), "Flow2");

    let logo = match &compiled.flowables[3] {
        Flowable::Image(image) => image,
        other => panic!("expected image flowable, got {other:?}"),
    };
    assert_eq!(logo.src, "images/logo.png");
    assert_eq!(logo.display_width, Some(72.0));
    assert_eq!(logo.alt.as_deref(), Some("Logo"));
    assert!((logo.height(200.0) - 36.0).abs() < 0.01);

    let inline = match &compiled.flowables[4] {
        Flowable::Image(image) => image,
        other => panic!("expected inline image flowable, got {other:?}"),
    };
    assert_eq!(inline.src, "images/inline.png");
    assert_eq!(inline.display_width, Some(50.0));

    let instream = match &compiled.flowables[5] {
        Flowable::Image(image) => image,
        other => panic!("expected instream image flowable, got {other:?}"),
    };
    // Inline SVG becomes a self-contained SVG data URI so the renderer can
    // rasterize it without a side-channel table.
    assert!(
        instream.src.starts_with("data:image/svg+xml;base64,"),
        "{}",
        instream.src
    );
    assert_eq!(instream.display_width, Some(40.0));
    assert!((instream.height(80.0) - 20.0).abs() < 0.01);

    let stretched = match &compiled.flowables[6] {
        Flowable::Image(image) => image,
        other => panic!("expected instream image flowable, got {other:?}"),
    };
    let width_mm = 197.0 * 72.0 / 25.4;
    let height_mm = 2.75 * 72.0 / 25.4;
    assert!((stretched.display_width.unwrap() - width_mm).abs() < 0.01);
    assert!((stretched.display_height.unwrap() - height_mm).abs() < 0.01);
    assert!((stretched.height(500.0) - height_mm).abs() < 0.01);
    validate_layout(&compiled);
}

#[test]
fn diagnoses_invalid_values_unknown_properties_and_vendor_elements() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:fox="urn:fop">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="huge" keep-together="sometimes" break-before="sometimes"
          writing-mode="sideways" text-decoration="blink" hyphenate="true">bad</fo:block>
      <fo:block>text<fo:inline><fox:mystery-extension internal-destination="x"/></fo:inline></fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    let messages: Vec<&str> = compiled
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    let codes: Vec<&str> = compiled
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    let property_diagnostics = codes.iter().filter(|code| **code == "ARO-FO-002").count();
    assert_eq!(property_diagnostics, 6, "{messages:?}");
    assert_eq!(
        codes.iter().filter(|code| **code == "ARO-FO-003").count(),
        1
    );
    let joined = messages.join(" ");
    for needle in [
        "font-size",
        "keep-together",
        "break-before",
        "writing-mode",
        "text-decoration",
        "hyphenate",
        "fox:mystery-extension",
    ] {
        assert!(joined.contains(needle), "missing {needle} in {joined}");
    }
    validate_layout(&compiled);
}

#[test]
fn compiled_flowables_layout_through_the_engine() {
    let xml = r#"
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" size="A4" margin="20mm">
      <fo:region-body/>
      <fo:region-before extent="10mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:static-content flow-name="xsl-region-before">
      <fo:block>Header <fo:page-number/></fo:block>
    </fo:static-content>
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="Times-Roman" font-size="10pt">Hello world.</fo:block>
      <fo:block space-before="6pt">Second paragraph.</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
"#;
    let compiled = compile(xml).expect("compiles");
    let master = compiled
        .layout_spec
        .page_masters
        .get(&compiled.default_page_master)
        .expect("page master");
    let document = DocumentInfo {
        id: None,
        title: "Test".to_string(),
        lang: "en".to_string(),
        direction: Direction::Ltr,
    };
    let psm = arrolio::engine::layout_flowables(
        master,
        &compiled.default_page_master,
        &compiled.flowables,
        document,
        Some(&compiled.layout_spec),
    );
    assert!(!psm.pages.is_empty());
    let value = serde_json::to_value(&psm).expect("psm serializes");
    schema::validate("psm", &value).expect("psm validates");
}
