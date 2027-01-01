//! CJK composition tests: ruby, kenten, warichu, mojikumi, shatai and grid.

use arrolio::cjk_compose::{
    gyoudori_lines, kenten_mark, layout_kenten, layout_ruby, layout_warichu, mojikumi_metrics,
    place_band, CharacterAlignment, GridBand, KentenAlignment, KentenKind, KentenPosition,
    KentenSpec, MojikumiSettings, RubyAlignment, RubyOverhang, RubyParentSpacing, RubySpec, Shatai,
    WarichuAlignment, WarichuSpec,
};
use arrolio::error::ModelError;

fn approx(left: f64, right: f64, tolerance: f64) -> bool {
    (left - right).abs() <= tolerance
}

#[test]
fn ruby_aligns_short_readings_over_parent() {
    let parent = [12.0, 12.0];
    let ruby = [6.0, 6.0];
    let cases: &[(RubyAlignment, Vec<f64>)] = &[
        (RubyAlignment::Left, vec![0.0, 6.0]),
        (RubyAlignment::Center, vec![6.0, 12.0]),
        (RubyAlignment::Right, vec![12.0, 18.0]),
        (RubyAlignment::FullJustify, vec![0.0, 18.0]),
        (RubyAlignment::Jis, vec![3.0, 15.0]),
        (RubyAlignment::EqualAki, vec![4.0, 14.0]),
        (RubyAlignment::OneAki, vec![3.0, 15.0]),
    ];
    for (alignment, expected) in cases {
        let spec = RubySpec {
            alignment: *alignment,
            ..RubySpec::default()
        };
        let layout = layout_ruby(&parent, &ruby, 12.0, &spec).expect("ruby layouts");
        assert_eq!(layout.ruby_size, 6.0);
        assert_eq!(layout.ruby_width, 12.0);
        assert_eq!(layout.parent_width, 24.0);
        for (actual, wanted) in layout.ruby_positions.iter().zip(expected) {
            assert!(
                approx(*actual, *wanted, 1e-9),
                "{alignment:?}: {actual} != {wanted}"
            );
        }
        assert_eq!(layout.overhang_before, 0.0);
        assert_eq!(layout.overhang_after, 0.0);
    }
}

#[test]
fn ruby_scales_long_readings_when_enabled() {
    let spec = RubySpec {
        auto_scaling: true,
        scaling_min: 0.66,
        ..RubySpec::default()
    };
    let layout = layout_ruby(&[12.0, 12.0], &[10.0, 10.0, 10.0], 12.0, &spec).expect("ruby");
    assert!(approx(layout.ruby_scale, 0.8, 1e-9));
    assert!(approx(layout.ruby_width, 24.0, 1e-9));
    for (actual, wanted) in layout.ruby_positions.iter().zip([0.0, 8.0, 16.0]) {
        assert!(approx(*actual, wanted, 1e-9));
    }

    // Minimum scale stops shrinking below scaling_min.
    let spec = RubySpec {
        auto_scaling: true,
        scaling_min: 0.66,
        ..RubySpec::default()
    };
    let layout = layout_ruby(&[10.0], &[10.0, 10.0, 10.0], 12.0, &spec).expect("ruby");
    assert!(approx(layout.ruby_scale, 0.66, 1e-9));
    assert!(approx(layout.ruby_width, 19.8, 1e-9));
}

#[test]
fn ruby_overhang_and_parent_spacing() {
    let parent = [12.0, 12.0];
    let ruby = [8.0, 8.0, 8.0, 8.0];

    // No overhang, Aki 1-2-1: excess 8 points go into parent spacing (2/4/2).
    let spec = RubySpec {
        overhang: RubyOverhang::None,
        parent_spacing: RubyParentSpacing::Aki121,
        ..RubySpec::default()
    };
    let layout = layout_ruby(&parent, &ruby, 12.0, &spec).expect("ruby");
    assert!(approx(layout.parent_spacing_before, 2.0, 1e-9));
    assert!(approx(layout.parent_spacing_between, 4.0, 1e-9));
    assert!(approx(layout.parent_spacing_after, 2.0, 1e-9));
    assert!(approx(layout.overhang_before, 0.0, 1e-9));
    assert_eq!(layout.ruby_positions, vec![0.0, 8.0, 16.0, 24.0]);
    assert_eq!(layout.parent_positions, vec![2.0, 18.0]);

    // One-ruby overhang (8 pt per side) lets the 8 pt excess hang equally.
    let spec = RubySpec {
        overhang: RubyOverhang::OneRuby,
        parent_spacing: RubyParentSpacing::Aki121,
        ..RubySpec::default()
    };
    let layout = layout_ruby(&parent, &ruby, 12.0, &spec).expect("ruby");
    assert!(approx(layout.overhang_before, 4.0, 1e-9));
    assert!(approx(layout.overhang_after, 4.0, 1e-9));
    assert_eq!(layout.parent_spacing_before, 0.0);
    assert_eq!(layout.ruby_positions, vec![-4.0, 4.0, 12.0, 20.0]);
    assert!(layout.overhang_before > 0.0);
    assert_eq!(
        layout.position,
        arrolio::cjk_compose::RubyPosition::AboveRight
    );
}

#[test]
fn ruby_rejects_bad_inputs() {
    assert!(matches!(
        layout_ruby(&[], &[6.0], 12.0, &RubySpec::default()),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        layout_ruby(&[10.0], &[-1.0], 12.0, &RubySpec::default()),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        layout_ruby(&[10.0], &[6.0], 0.0, &RubySpec::default()),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn kenten_marks_and_placement() {
    assert_eq!(kenten_mark(KentenKind::SesameDot, ""), "\u{FE45}");
    assert_eq!(kenten_mark(KentenKind::WhiteCircle, "x"), "\u{25CB}");
    assert_eq!(kenten_mark(KentenKind::SesameDot, "○"), "○");
    assert_eq!(kenten_mark(KentenKind::Custom, ""), "\u{FE45}");
    assert_eq!(kenten_mark(KentenKind::Custom, "1234567890"), "12345678");
    assert_eq!(KentenKind::Custom.mark(), None);

    let spec = KentenSpec {
        distance: 1.0,
        ..KentenSpec::default()
    };
    let horizontal = layout_kenten(&[10.0, 20.0], 10.0, &spec, true).expect("horizontal kenten");
    assert_eq!(horizontal.len(), 2);
    assert_eq!(horizontal[0].font_size, 5.0);
    assert_eq!(horizontal[0].width, 5.0);
    assert_eq!(horizontal[0].height, 5.0);
    assert!(approx(horizontal[0].x, 2.5, 1e-9));
    assert!(approx(horizontal[0].y, -6.0, 1e-9));
    assert!(approx(horizontal[1].x, 7.5, 1e-9));

    let start = KentenSpec {
        alignment: KentenAlignment::Start,
        position: KentenPosition::BelowLeft,
        distance: 1.0,
        ..KentenSpec::default()
    };
    let placed = layout_kenten(&[10.0], 10.0, &start, true).expect("start kenten");
    assert_eq!(placed[0].x, 0.0);
    assert_eq!(placed[0].y, 1.0);

    let vertical = layout_kenten(&[12.0], 10.0, &spec, false).expect("vertical kenten");
    assert!(approx(vertical[0].x, 11.0, 1e-9));
    assert!(approx(vertical[0].y, 3.5, 1e-9));

    let below = KentenSpec {
        position: KentenPosition::BelowLeft,
        distance: 1.0,
        ..KentenSpec::default()
    };
    let vertical = layout_kenten(&[12.0], 10.0, &below, false).expect("vertical below");
    assert!(approx(vertical[0].x, -6.0, 1e-9));

    let bad = KentenSpec {
        size: Some(-1.0),
        ..KentenSpec::default()
    };
    assert!(matches!(
        layout_kenten(&[10.0], 10.0, &bad, true),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn warichu_splits_rows_balanced() {
    let specification = WarichuSpec::default();
    let layout = layout_warichu(&[10.0; 6], 11.0, &specification).expect("warichu");
    assert_eq!(layout.rows.len(), 2);
    assert_eq!(
        layout.rows[0],
        arrolio::cjk_compose::WarichuRow {
            start: 0,
            end: 3,
            width: 30.0
        }
    );
    assert_eq!(
        layout.rows[1],
        arrolio::cjk_compose::WarichuRow {
            start: 3,
            end: 6,
            width: 30.0
        }
    );
    assert_eq!(layout.total_width, 30.0);
    assert!(approx(layout.line_size, 5.5, 1e-9));
    assert!(approx(layout.height, 11.0, 1e-9));

    let spaced = WarichuSpec {
        lines: 3,
        line_gap: 1.0,
        alignment: WarichuAlignment::Center,
        ..WarichuSpec::default()
    };
    let layout = layout_warichu(&[10.0, 10.0, 10.0, 10.0, 10.0, 10.0], 11.0, &spaced)
        .expect("warichu with gap");
    assert_eq!(layout.rows.len(), 3);
    assert_eq!(layout.rows.iter().map(|row| row.width).sum::<f64>(), 60.0);
    assert_eq!(layout.total_width, 20.0);
    assert!(approx(layout.height, 3.0 * 5.5 + 2.0, 1e-9));
    assert_eq!(layout.alignment, WarichuAlignment::Center);

    let odd = layout_warichu(&[10.0; 5], 11.0, &specification).expect("odd warichu");
    assert_eq!(odd.rows.len(), 2);
    assert_eq!(odd.total_width, 30.0);
    assert_eq!(odd.rows.iter().map(|row| row.width).sum::<f64>(), 50.0);

    assert!(matches!(
        layout_warichu(&[-1.0], 11.0, &specification),
        Err(ModelError::Validation(_))
    ));
    let zero_lines = WarichuSpec {
        lines: 0,
        ..WarichuSpec::default()
    };
    assert!(matches!(
        layout_warichu(&[10.0], 11.0, &zero_lines),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn mojikumi_metrics_cover_punctuation_and_space() {
    let settings = MojikumiSettings::default();
    let closing = mojikumi_metrics('。', 10.0, 10.0, false, true, false, &settings);
    assert_eq!(closing.trailing_trim, 5.0);
    assert_eq!(closing.shrink, 0.0);
    let adjacent = mojikumi_metrics('、', 10.0, 10.0, false, false, true, &settings);
    assert_eq!(adjacent.shrink, 5.0);
    let opening = mojikumi_metrics('「', 10.0, 10.0, true, false, false, &settings);
    assert_eq!(opening.leading_trim, 5.0);
    let dot = mojikumi_metrics('・', 10.0, 10.0, false, false, false, &settings);
    assert_eq!(dot.shrink, 2.5);
    let ideographic = mojikumi_metrics('\u{3000}', 10.0, 10.0, false, false, false, &settings);
    assert_eq!(ideographic.shrink, 5.0);
    assert_eq!(ideographic.stretch, 5.0);
    let plain = mojikumi_metrics('漢', 10.0, 10.0, true, true, true, &settings);
    assert_eq!(plain.shrink, 0.0);
    assert_eq!(plain.stretch, 0.0);
    assert_eq!(plain.leading_trim, 0.0);
    assert_eq!(plain.trailing_trim, 0.0);

    let disabled = MojikumiSettings {
        compress_opening: false,
        compress_closing: false,
        compress_middle_dot: false,
        trim_ideographic_space: false,
        ..MojikumiSettings::default()
    };
    let off = mojikumi_metrics('。', 10.0, 10.0, false, true, true, &disabled);
    assert_eq!(off.trailing_trim, 0.0);
    assert_eq!(off.shrink, 0.0);
    assert_eq!(
        mojikumi_metrics('x', f64::NAN, 10.0, false, false, false, &settings).shrink,
        0.0
    );
}

#[test]
fn shatai_matches_phototypesetting_matrices() {
    let shatai = Shatai::from_percent(20.0, 60.0, false, false).expect("shatai");
    assert!(approx(shatai.magnification, 0.2, 1e-12));
    let linear = shatai.linear(false);
    let expected = [0.85, 0.0866, 0.0866, 0.95];
    for (actual, wanted) in linear.iter().zip(expected) {
        assert!(approx(*actual, wanted, 1e-3), "{linear:?}");
    }

    let adjusted = Shatai::from_percent(10.0, 60.0, true, true).expect("adjusted shatai");
    let linear = adjusted.linear(true);
    let expected = [0.9222, 0.0843, 0.0, 0.9759];
    for (actual, wanted) in linear.iter().zip(expected) {
        assert!(approx(*actual, wanted, 1e-3), "{linear:?}");
    }
    assert!(approx(
        shatai.extent(false, 10.0, 10.0),
        0.85 + 0.0866,
        1e-3
    ));
    assert!(approx(
        adjusted.extent(true, 10.0, 10.0),
        0.9759 + 0.0843,
        1e-3
    ));

    assert!(Shatai::from_percent(0.0, 60.0, false, false).is_none());
    let clamped = Shatai::from_percent(150.0, -45.0, false, false).expect("clamped");
    assert_eq!(clamped.magnification, 0.9);
    assert!(approx(clamped.angle, 135.0, 1e-9));
}

#[test]
fn grid_gyoudori_bands_hold_reference() {
    assert_eq!(gyoudori_lines(12.0, 12.0, 1), 2);
    assert_eq!(gyoudori_lines(0.0, 12.0, 1), 1);
    assert_eq!(gyoudori_lines(5.0, 12.0, 3), 3);
    assert_eq!(gyoudori_lines(1e9, 1.0, 1), 100);

    let band = GridBand {
        natural: 25.0,
        floor: f64::NEG_INFINITY,
        free: None,
        pending: 0.0,
        fixed: false,
        lines: 1,
        span: 0.0,
        at_reference: false,
    };
    assert_eq!(
        place_band((0.0, 12.0), CharacterAlignment::Baseline, &band),
        (36.0, 48.0)
    );
    assert_eq!(
        place_band((0.0, 12.0), CharacterAlignment::EmTop, &band),
        (36.0, 48.0)
    );
    let two = GridBand { lines: 2, ..band };
    assert_eq!(
        place_band((0.0, 12.0), CharacterAlignment::EmTop, &two),
        (36.0, 60.0)
    );
    assert_eq!(
        place_band((0.0, 12.0), CharacterAlignment::EmCenter, &two),
        (42.0, 60.0)
    );
    assert_eq!(
        place_band((0.0, 12.0), CharacterAlignment::Baseline, &two),
        (48.0, 60.0)
    );
}
