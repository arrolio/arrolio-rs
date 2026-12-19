use arrolio::common::{Alignment, Length};
use arrolio::css::compile;
use arrolio::layoutspec::PageSize;

#[test]
fn compiles_page_rules_and_style_rules() {
    let css = r#"
        @page { size: A4; margin: 20mm; margin-top: 30mm; }
        @page cover { size: 148mm 210mm; }
        p { font-family: "Times-Roman"; font-size: 10pt; color: #222222; text-align: justify; }
    "#;
    let compiled = compile(css);
    assert!(compiled.diagnostics.is_empty());
    let body = compiled.layout_spec.page_masters.get("body").unwrap();
    assert_eq!(
        body.size,
        PageSize::Named(arrolio::layoutspec::PageSizeName::A4)
    );
    let cover = compiled.layout_spec.page_masters.get("cover").unwrap();
    match &cover.size {
        PageSize::Custom(size) => {
            assert!((size.width - 148.0 * 2.83464567).abs() < 0.01);
            assert!((size.height - 210.0 * 2.83464567).abs() < 0.01);
        }
        other => panic!("expected custom size, got {other:?}"),
    }
    let style = compiled
        .layout_spec
        .styles
        .as_ref()
        .unwrap()
        .get("p")
        .unwrap();
    assert_eq!(style.font.as_deref(), Some("Times-Roman"));
    assert_eq!(style.size, Some(Length::Float(10.0)));
    assert_eq!(style.align, Some(Alignment::Justify));
}

#[test]
fn reports_typed_diagnostics_for_unsupported_constructs() {
    let css = r#"
        @page { @top-center { content: "T"; } }
        @font-face { font-family: "X"; }
        a:hover { color: red; }
        div { background: red; }
    "#;
    let compiled = compile(css);
    let codes: Vec<&str> = compiled
        .diagnostics
        .iter()
        .map(|d| d.code.as_str())
        .collect();
    assert_eq!(
        codes,
        vec!["ARO-CSS-002", "ARO-CSS-002", "ARO-CSS-003", "ARO-CSS-001"]
    );
}
