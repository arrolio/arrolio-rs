//! Line-level composition tests: prioritized elastic justification,
//! balanced ragged breaking, tabs, paragraph rules/shading and optical hang.

use arrolio::common::Rect;
use arrolio::compose::{
    balanced_ragged_breaks, hang, justify_glyphs, optical_hang_left, optical_hang_right,
    paragraph_rule_geometry, place_segments, tiered_ratio, ComposeGlyph, ParagraphRules, RuleLine,
    RuleStyle, Shading, Spacing, TabAlign, TabSegment, TabStop, TIER_COST,
};
use arrolio::error::ModelError;

#[test]
fn tiers_are_used_in_order() {
    // Word stretch alone.
    let (ratio, ok) = tiered_ratio(5.0, [10.0, 10.0, 10.0], [0.0; 3], 10.0);
    assert!(ok && (ratio - 0.5).abs() < 1e-9);
    // Word saturated, half the letter tier.
    let (ratio, _) = tiered_ratio(15.0, [10.0, 10.0, 10.0], [0.0; 3], 10.0);
    assert!((ratio - (1.0 + 0.5 * TIER_COST[1])).abs() < 1e-9);
    // Beyond every tier: unbounded word spacing.
    let (ratio, _) = tiered_ratio(40.0, [10.0, 10.0, 10.0], [0.0; 3], 10.0);
    assert!(ratio > 2.0);
    // Shrink beyond the tiers is infeasible.
    assert!(!tiered_ratio(-25.0, [0.0; 3], [10.0, 10.0, 0.0], 0.0).1);
    assert!(tiered_ratio(-15.0, [0.0; 3], [10.0, 10.0, 0.0], 0.0).1);
}

fn natural(glyphs: &[ComposeGlyph], adjustments: &[f64]) -> f64 {
    glyphs
        .iter()
        .zip(adjustments.iter())
        .map(|(glyph, adjustment)| glyph.advance + adjustment)
        .sum()
}

#[test]
fn justified_lines_consume_word_then_letter_tiers() {
    let glyphs = vec![
        ComposeGlyph::new(10.0, Some('a')),
        ComposeGlyph::new(10.0, Some('b')),
        ComposeGlyph::space(5.0),
        ComposeGlyph::new(10.0, Some('c')),
    ];
    let mut spacing = Spacing {
        justify: true,
        letter_max: 0.1,
        ..Spacing::default()
    };
    // Word space stretch capacity: 5 * (1.33 - 1.0) = 1.65.
    let result = justify_glyphs(&glyphs, 36.65, &spacing);
    assert!(result.feasible);
    assert!((natural(&glyphs, &result.adjustments) - 36.65).abs() < 1e-6);
    assert!((result.tier_used[0] - 1.65).abs() < 1e-9);
    assert_eq!(result.tier_used[1], 0.0);
    assert!((result.adjustments[2] - 1.65).abs() < 1e-9);
    assert!((result.ratio - 1.0).abs() < 1e-9);

    // Additional 0.75 pt spills into the letter tier: space width 5,
    // letter capacity per non-space glyph is 5 * 0.1 = 0.5 (three glyphs = 1.5).
    let result = justify_glyphs(&glyphs, 37.4, &spacing);
    assert!(result.feasible);
    assert!((result.tier_used[0] - 1.65).abs() < 1e-9);
    assert!((result.tier_used[1] - 0.75).abs() < 1e-9);
    assert!((natural(&glyphs, &result.adjustments) - 37.4).abs() < 1e-6);
    assert!((result.ratio - (1.0 + 0.75 * 0.75 / 1.5)).abs() < 1e-9);
    // Each non-space glyph receives 0.25 of the letter adjustment.
    for index in [0usize, 1, 3] {
        assert!((result.adjustments[index] - 0.25).abs() < 1e-9);
    }

    // Shrink: word capacity 5 * (1.0 - 0.8) = 1.0.
    spacing.letter_max = 0.0;
    let result = justify_glyphs(&glyphs, 34.0, &spacing);
    assert!(result.feasible);
    assert!((result.tier_used[0] - 1.0).abs() < 1e-9);
    assert!((result.adjustments[2] + 1.0).abs() < 1e-9);
    assert!((natural(&glyphs, &result.adjustments) - 34.0).abs() < 1e-6);

    // Shrink beyond every tier is infeasible and leaves glyphs untouched.
    let result = justify_glyphs(&glyphs, 30.0, &spacing);
    assert!(!result.feasible);
    assert_eq!(result.adjustments, vec![0.0; glyphs.len()]);
}

#[test]
fn justified_lines_overflow_into_word_spaces_or_cjk() {
    let mut spacing = Spacing {
        justify: true,
        ..Spacing::default()
    };
    let glyphs = vec![
        ComposeGlyph::new(10.0, Some('a')),
        ComposeGlyph::space(5.0),
        ComposeGlyph::new(10.0, Some('b')),
    ];
    // 25 + 1.65 word capacity + 5 CJK-free overflow: stretch to 30.
    let result = justify_glyphs(&glyphs, 30.0, &spacing);
    assert!(result.feasible);
    assert!((natural(&glyphs, &result.adjustments) - 30.0).abs() < 1e-6);
    assert!(result.adjustments[1] > 1.65);
    assert!(result.ratio.is_finite());

    // A CJK line with no word spaces opens its characters evenly.
    spacing.justify = true;
    let cjk = vec![
        ComposeGlyph::new(10.0, Some('漢')),
        ComposeGlyph::new(10.0, Some('字')),
        ComposeGlyph::new(10.0, Some('組')),
    ];
    let result = justify_glyphs(&cjk, 33.0, &spacing);
    assert!(result.feasible);
    assert!((natural(&cjk, &result.adjustments) - 33.0).abs() < 1e-6);
    for adjustment in &result.adjustments {
        assert!((*adjustment - 1.0).abs() < 1e-9);
    }
}

#[test]
fn balanced_ragged_breaks_balance_line_slack() {
    let words = [20.0, 20.0, 20.0, 20.0, 20.0];
    let lines = balanced_ragged_breaks(&words, 5.0, 50.0).expect("lines");
    assert_eq!(lines.len(), 3);
    let mut widths = Vec::new();
    for line in &lines {
        let width = words[line.start..line.end].iter().sum::<f64>() + 5.0 * (line.len() - 1) as f64;
        assert!(width <= 50.0 + 1e-9);
        widths.push(width);
    }
    let min_width = widths.iter().copied().fold(f64::INFINITY, f64::min);
    let max_width = widths.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_width - min_width <= 25.0 + 1e-9,
        "balanced widths: {widths:?}"
    );
    assert_eq!(
        balanced_ragged_breaks(&words, 5.0, 50.0),
        Some(lines.clone())
    );

    // A shorter measure where three words fit yields better balance.
    let words = [10.0, 10.0, 10.0, 10.0, 10.0, 10.0];
    let lines = balanced_ragged_breaks(&words, 5.0, 35.0).expect("lines");
    assert_eq!(
        lines
            .iter()
            .map(|line| (line.start, line.end))
            .collect::<Vec<_>>(),
        vec![(0, 2), (2, 4), (4, 6)]
    );

    assert!(balanced_ragged_breaks(&[], 5.0, 50.0).is_none());
    assert!(balanced_ragged_breaks(&[60.0], 5.0, 50.0).is_none());
    assert!(balanced_ragged_breaks(&[10.0], -1.0, 50.0).is_none());
    assert!(balanced_ragged_breaks(&[10.0], 5.0, 0.0).is_none());
}

#[test]
fn tab_segments_place_against_stops_and_default_tab() {
    let segments = vec![
        TabSegment {
            width: 20.0,
            decimal_prefix_width: None,
        },
        TabSegment {
            width: 30.0,
            decimal_prefix_width: None,
        },
        TabSegment {
            width: 40.0,
            decimal_prefix_width: None,
        },
    ];
    let stops = vec![
        TabStop {
            position: 50.0,
            align: TabAlign::Center,
            leader: None,
        },
        TabStop {
            position: 120.0,
            align: TabAlign::Right,
            leader: Some('.'),
        },
    ];
    let placed = place_segments(0.0, &segments, &stops, 100.0).expect("tabs");
    assert_eq!(
        placed,
        vec![
            arrolio::compose::PlacedSegment {
                x: 0.0,
                width: 20.0
            },
            arrolio::compose::PlacedSegment {
                x: 35.0,
                width: 30.0
            },
            arrolio::compose::PlacedSegment {
                x: 80.0,
                width: 40.0
            },
        ]
    );

    // Decimal alignment uses the prefix width before the decimal point.
    let decimal = TabSegment {
        width: 25.0,
        decimal_prefix_width: Some(10.0),
    };
    let placed = place_segments(
        0.0,
        &[
            TabSegment {
                width: 15.0,
                decimal_prefix_width: None,
            },
            decimal,
        ],
        &[TabStop {
            position: 80.0,
            align: TabAlign::Decimal,
            leader: None,
        }],
        50.0,
    )
    .expect("decimal tabs");
    assert_eq!(placed[1].x, 70.0);

    // Default tab advances to the next multiple beyond the cursor.
    let placed = place_segments(0.0, &segments[..2], &[], 100.0).expect("default tabs");
    assert_eq!(placed[1].x, 100.0);

    assert!(matches!(
        place_segments(0.0, &segments, &stops, 0.0),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        place_segments(
            0.0,
            &[TabSegment {
                width: -1.0,
                decimal_prefix_width: None
            }],
            &stops,
            50.0
        ),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn paragraph_rules_and_shading_geometry() {
    let block = Rect {
        x: 10.0,
        y: 100.0,
        width: 200.0,
        height: 50.0,
    };
    let rules = ParagraphRules {
        above: Some(RuleLine {
            offset: 6.0,
            width: 1.0,
            style: RuleStyle::Solid,
            color: Some("black".to_string()),
        }),
        below: Some(RuleLine {
            offset: 4.0,
            width: 0.5,
            style: RuleStyle::Dashed,
            color: None,
        }),
        shading: Some(Shading {
            color: "paper".to_string(),
            tint: 0.25,
        }),
    };
    let geometry = paragraph_rule_geometry(block, &rules).expect("geometry");
    assert_eq!(geometry.len(), 3);
    assert_eq!(
        geometry[0].rect,
        Rect {
            x: 10.0,
            y: 93.0,
            width: 200.0,
            height: 1.0,
        }
    );
    assert_eq!(geometry[0].style, RuleStyle::Solid);
    assert_eq!(geometry[1].rect.y, 154.0);
    assert_eq!(geometry[1].style, RuleStyle::Dashed);
    assert_eq!(geometry[2].rect, block);
    assert_eq!(geometry[2].color.as_deref(), Some("paper"));

    let bad = ParagraphRules {
        shading: Some(Shading {
            color: "paper".to_string(),
            tint: 2.0,
        }),
        ..ParagraphRules::default()
    };
    assert!(matches!(
        paragraph_rule_geometry(block, &bad),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn optical_hang_protrudes_punctuation() {
    assert_eq!(hang('.'), (0.0, 1.0));
    assert_eq!(hang(','), (0.0, 1.0));
    assert_eq!(hang('"'), (1.0, 1.0));
    assert_eq!(hang('('), (0.1, 0.0));
    assert_eq!(hang('T'), (0.05, 0.05));
    assert_eq!(hang('x'), (0.0, 0.0));

    let mut spacing = Spacing {
        optical: true,
        optical_size: Some(12.0),
        ..Spacing::default()
    };
    // At the same size, 100% right hang for a period.
    assert!((optical_hang_right('.', 10.0, 12.0, &spacing) - 10.0).abs() < 1e-9);
    // Scaling from 12pt setting to a 24pt glyph halves the proportional hang.
    assert!((optical_hang_left('"', 10.0, 24.0, &spacing) - 5.0).abs() < 1e-9);
    spacing.optical = false;
    assert_eq!(optical_hang_left('"', 10.0, 12.0, &spacing), 0.0);
    assert_eq!(optical_hang_right('.', 10.0, 12.0, &spacing), 0.0);
}
