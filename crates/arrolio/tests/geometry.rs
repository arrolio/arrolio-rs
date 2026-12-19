use std::collections::BTreeMap;

use arrolio::common::{BoxEdges, Length, LengthUnit, Rect};
use arrolio::geometry::{length_to_pt, page_size_pt, PageGeometry};
use arrolio::layoutspec::{
    LayoutSpec, Margins, PageMaster, PageSize, PageSizeName, RegionSide, RegionSpec,
};

const MM: f64 = 2.83464567;

fn mm(value: f64) -> Length {
    Length::WithUnit {
        value,
        unit: LengthUnit::Mm,
    }
}

fn region(name: &str, side: RegionSide, extent: Option<Length>) -> RegionSpec {
    RegionSpec {
        name: name.to_string(),
        side: Some(side),
        extent,
        margin: None,
        alignment: None,
    }
}

#[test]
fn length_conversion_matches_ruby_constants() {
    assert_eq!(length_to_pt(&Length::Integer(12)), Some(12.0));
    assert_eq!(length_to_pt(&mm(10.0)), Some(10.0 * MM));
    assert_eq!(
        length_to_pt(&Length::WithUnit {
            value: 1.0,
            unit: LengthUnit::In
        }),
        Some(72.0)
    );
    assert_eq!(
        length_to_pt(&Length::WithUnit {
            value: 1.0,
            unit: LengthUnit::Percent
        }),
        None
    );
}

#[test]
fn named_page_sizes_resolve_to_points() {
    let (w, h) = page_size_pt(&PageSize::Named(PageSizeName::A4));
    assert!((w - 595.276).abs() < 0.01);
    assert!((h - 841.89).abs() < 0.01);
    assert_eq!(
        page_size_pt(&PageSize::Named(PageSizeName::Letter)),
        (612.0, 792.0)
    );
}

#[test]
fn a4_geometry_matches_ruby_page_template() {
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
    regions.insert(
        "before".to_string(),
        region("before", RegionSide::Before, Some(mm(12.0))),
    );
    regions.insert(
        "after".to_string(),
        region("after", RegionSide::After, Some(mm(8.0))),
    );
    let master = PageMaster {
        size: PageSize::Named(PageSizeName::A4),
        margins: Margins::Edges(BoxEdges {
            top: Some(mm(30.0)),
            right: Some(mm(20.0)),
            bottom: Some(mm(20.0)),
            left: Some(mm(20.0)),
            start: None,
            end: None,
        }),
        bleed: None,
        regions,
        columns: None,
        character_grid: None,
        furniture: None,
    };
    let geometry = master.geometry("body");
    assert_eq!(geometry.page_master, "body");
    assert!((geometry.media_box.width - 595.276).abs() < 0.01);
    assert!((geometry.margins.top - 30.0 * MM).abs() < 0.01);
    assert!((geometry.region_extents.before - 12.0 * MM).abs() < 0.01);
    assert!((geometry.region_extents.after - 8.0 * MM).abs() < 0.01);
    let body = geometry.body().unwrap();
    assert!((body.x - 20.0 * MM).abs() < 0.01);
    assert!((body.y - 20.0 * MM).abs() < 0.01);
    assert!((body.width - (595.276 - 40.0 * MM)).abs() < 0.01);
    assert!((body.height - (841.89 - 50.0 * MM)).abs() < 0.01);
    let before = geometry.region("before").unwrap();
    assert!((before.y - (841.89 - 30.0 * MM)).abs() < 0.01);
    assert!((before.height - 12.0 * MM).abs() < 0.01);
    let after = geometry.region("after").unwrap();
    assert!((after.y - (20.0 * MM - 8.0 * MM)).abs() < 0.01);
    assert!((after.width - body.width).abs() < 0.01);
}

#[test]
fn fixture_layoutspec_geometry_and_unknown_master_error() {
    let json = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/fixtures/layoutspec/valid-minimal.json"),
    )
    .unwrap();
    let spec: LayoutSpec = serde_json::from_str(&json).unwrap();
    let geometry: PageGeometry = spec.page_geometry("body").unwrap();
    assert_eq!(geometry.media_box.width, 595.276);
    assert_eq!(geometry.margins.left, 72.0);
    assert!(matches!(
        spec.page_geometry("missing"),
        Err(arrolio::ModelError::Validation(_))
    ));
    let _ = Rect {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
}
