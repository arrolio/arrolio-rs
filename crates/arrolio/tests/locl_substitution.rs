//! OpenType `locl` language-localized glyph substitution: BCP 47 →
//! OpenType language-system tag mapping, GSUB `locl` parsing, and the
//! encoder / embedder / metrics / PDF rendering integration.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use arrolio::common::{Direction, Length, WritingMode};
use arrolio::engine::layout_flowables;
use arrolio::flowables::{Flowable, TextFlowable, TextStyle};
use arrolio::font_embed::{Embedder, TextEncoder};
use arrolio::fontmetrics::{GlyphMeasurer, Registry};
use arrolio::gsub::{language_system_tag, LocalizedSubstitutions};
use arrolio::layoutspec::{Margins, PageMaster, PageSize, PageSizeName};
use arrolio::pps::lower_psm;
use arrolio::psm::{BoxItem, DocumentInfo, LayoutDocument};
use arrolio::render_pdf::{render_pdf_with_options, RenderOptions};
use arrolio::textlayout::ParagraphRun;

use common::font::{
    build_font, build_gsub, gsub_extension_wrapped, gsub_lookup_table, gsub_single_array,
    gsub_single_delta, write_font, FontSpec, GsubFeatureDef, GsubLangSysDef, GsubScriptDef,
};

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("arrolio-locl-{}-{name}", std::process::id()))
        .join("TestFont.ttf")
}

static REGISTRY_LOCK: Mutex<()> = Mutex::new(());

fn lock_registry() -> MutexGuard<'static, ()> {
    REGISTRY_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// GSUB with a named `ZHT ` LangSys `locl` feature (`2 -> 7`) and a
/// default LangSys `vrt2` feature (`7 -> 8`). No default `locl`.
fn locl_and_vertical_gsub() -> Vec<u8> {
    build_gsub(
        &[
            GsubFeatureDef {
                tag: "locl",
                lookups: &[0],
            },
            GsubFeatureDef {
                tag: "vrt2",
                lookups: &[1],
            },
        ],
        &[GsubScriptDef {
            tag: "hani",
            default_features: &[1],
            lang_systems: &[GsubLangSysDef {
                tag: "ZHT ",
                features: &[0],
            }],
        }],
        &[
            gsub_lookup_table(1, &[gsub_single_array(&[2], &[7])]),
            gsub_lookup_table(1, &[gsub_single_array(&[7], &[8])]),
        ],
    )
}

/// GSUB where the named `ZHT ` LangSys `locl` maps `2 -> 7` and the
/// default LangSys `locl` maps `2 -> 8`.
fn locl_named_and_default_gsub() -> Vec<u8> {
    build_gsub(
        &[
            GsubFeatureDef {
                tag: "locl",
                lookups: &[0],
            },
            GsubFeatureDef {
                tag: "locl",
                lookups: &[1],
            },
        ],
        &[GsubScriptDef {
            tag: "hani",
            default_features: &[1],
            lang_systems: &[GsubLangSysDef {
                tag: "ZHT ",
                features: &[0],
            }],
        }],
        &[
            gsub_lookup_table(1, &[gsub_single_array(&[2], &[7])]),
            gsub_lookup_table(1, &[gsub_single_array(&[2], &[8])]),
        ],
    )
}

fn locl_font_spec(gsub: &[u8]) -> FontSpec<'_> {
    FontSpec {
        number_of_h_metrics: 10,
        extra_glyphs: 3,
        gsub: Some(gsub),
        ..FontSpec::default()
    }
}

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

fn document_info(lang: &str) -> DocumentInfo {
    DocumentInfo {
        id: None,
        title: "Localized forms".to_string(),
        lang: lang.to_string(),
        direction: Direction::Ltr,
    }
}

fn pdf_streams(bytes: &[u8]) -> Vec<String> {
    let document = eikogram_pdf::parse(bytes).expect("rendered PDF parses");
    let mut streams: Vec<Vec<u8>> = document
        .objects
        .values()
        .filter_map(|object| match &object.value {
            eikogram_pdf::model::Value::Stream { bytes, .. } => Some(bytes.clone()),
            _ => None,
        })
        .collect();
    streams.sort();
    streams
        .into_iter()
        .map(|stream| String::from_utf8_lossy(&stream).into_owned())
        .collect()
}

fn content_stream(bytes: &[u8]) -> String {
    pdf_streams(bytes)
        .into_iter()
        .find(|stream| stream.contains("BT\n"))
        .expect("content stream")
}

fn to_unicode_stream(bytes: &[u8]) -> String {
    pdf_streams(bytes)
        .into_iter()
        .find(|stream| stream.contains("begincmap"))
        .expect("ToUnicode stream")
}

#[test]
fn bcp47_tags_map_to_opentype_language_system_tags() {
    let _guard = lock_registry();
    assert_eq!(language_system_tag("zh-Hant"), Some("ZHT "));
    assert_eq!(language_system_tag("zh-Hant-TW"), Some("ZHT "));
    assert_eq!(language_system_tag("zh-TW"), Some("ZHT "));
    assert_eq!(language_system_tag("zh_Hant"), Some("ZHT "));
    assert_eq!(language_system_tag("zh-Hans"), Some("ZHS "));
    assert_eq!(language_system_tag("zh-CN"), Some("ZHS "));
    assert_eq!(language_system_tag("zh-Hant-HK"), Some("ZHH "));
    assert_eq!(language_system_tag("zh-HK"), Some("ZHH "));
    assert_eq!(language_system_tag("ja"), Some("JAN "));
    assert_eq!(language_system_tag("ja-JP"), Some("JAN "));
    assert_eq!(language_system_tag("ko"), Some("KOR "));
    assert_eq!(language_system_tag("ko-KR"), Some("KOR "));
    assert_eq!(language_system_tag("en"), None);
    assert_eq!(language_system_tag("fr"), None);
    assert_eq!(language_system_tag("zh"), None);
    assert_eq!(language_system_tag(""), None);
}

#[test]
fn gsub_locl_selects_named_language_system_over_default() {
    let _guard = lock_registry();
    let gsub = locl_named_and_default_gsub();
    let zht = LocalizedSubstitutions::from_gsub_table(&gsub, Some("ZHT "));
    assert!(!zht.is_empty());
    assert_eq!(zht.language_tag(), Some("ZHT "));
    assert_eq!(zht.substitute(2), 7);
    assert_eq!(zht.substitute(99), 99);
    assert_eq!(zht.substitutions(), &BTreeMap::from([(2, 7)]));

    let by_bcp47 = LocalizedSubstitutions::from_gsub_table_for_language(&gsub, "zh-Hant");
    assert_eq!(by_bcp47.substitute(2), 7);
    assert_eq!(by_bcp47.language_tag(), Some("ZHT "));

    // A language without a named LangSys falls back to the default
    // LangSys, which selects the other `locl` feature.
    let zhs = LocalizedSubstitutions::from_gsub_table(&gsub, Some("ZHS "));
    assert_eq!(zhs.substitute(2), 8);
    assert_eq!(zhs.language_tag(), None);
}

#[test]
fn gsub_locl_default_langsys_fallback_and_no_locl_is_empty() {
    let _guard = lock_registry();
    // Default LangSys (no requested language) supplies the mapping.
    let gsub = locl_named_and_default_gsub();
    let default = LocalizedSubstitutions::from_gsub_table(&gsub, None);
    assert_eq!(default.substitute(2), 8);
    assert_eq!(default.language_tag(), None);

    // `DFLT` script is the final fallback when the non-DFLT script has no
    // `locl`.
    let dflt_gsub = build_gsub(
        &[GsubFeatureDef {
            tag: "locl",
            lookups: &[0],
        }],
        &[
            GsubScriptDef {
                tag: "hani",
                default_features: &[],
                lang_systems: &[GsubLangSysDef {
                    tag: "ZHS ",
                    features: &[],
                }],
            },
            GsubScriptDef {
                tag: "DFLT",
                default_features: &[0],
                lang_systems: &[],
            },
        ],
        &[gsub_lookup_table(1, &[gsub_single_array(&[2], &[9])])],
    );
    let fallback = LocalizedSubstitutions::from_gsub_table(&dflt_gsub, Some("ZHT "));
    assert_eq!(fallback.substitute(2), 9);
    assert_eq!(fallback.language_tag(), None);

    // A font without a `locl` feature yields an empty map.
    let no_locl = build_gsub(
        &[GsubFeatureDef {
            tag: "vert",
            lookups: &[0],
        }],
        &[GsubScriptDef {
            tag: "hani",
            default_features: &[0],
            lang_systems: &[],
        }],
        &[gsub_lookup_table(1, &[gsub_single_array(&[2], &[7])])],
    );
    let empty = LocalizedSubstitutions::from_gsub_table(&no_locl, Some("ZHT "));
    assert!(empty.is_empty());
    assert_eq!(empty.substitute(2), 2);
    assert_eq!(empty.language_tag(), None);
    assert!(LocalizedSubstitutions::from_gsub_table(&[], Some("ZHT ")).is_empty());
}

#[test]
fn gsub_locl_extension_and_chained_lookups_compose() {
    let _guard = lock_registry();
    let gsub = build_gsub(
        &[GsubFeatureDef {
            tag: "locl",
            lookups: &[0, 1],
        }],
        &[GsubScriptDef {
            tag: "hani",
            default_features: &[0],
            lang_systems: &[GsubLangSysDef {
                tag: "ZHT ",
                features: &[0],
            }],
        }],
        &[
            gsub_lookup_table(7, &[gsub_extension_wrapped(gsub_single_delta(&[2], 10))]),
            gsub_lookup_table(1, &[gsub_single_array(&[12], &[30])]),
        ],
    );
    let locl = LocalizedSubstitutions::from_gsub_table(&gsub, Some("ZHT "));
    assert_eq!(locl.substitute(2), 30);
    assert_eq!(locl.substitute(12), 30);
    assert_eq!(locl.substitute(99), 99);
}

#[test]
fn text_encoder_applies_locl_and_composes_with_vertical_substitution() {
    let _guard = lock_registry();
    let gsub = locl_and_vertical_gsub();
    let path = temp_path("encoder");
    write_font(&path, &build_font(&locl_font_spec(&gsub)));
    let embedder = Embedder::new(&path, Some("LoclEncoder")).expect("embedder loads");

    let horizontal = TextEncoder::new(&embedder);
    assert_eq!(horizontal.encode("AB"), vec![0x00, 0x02, 0x00, 0x03]);

    let localized = TextEncoder::with_language(&embedder, "zh-Hant");
    assert_eq!(localized.language(), Some("zh-Hant"));
    assert_eq!(
        localized.localized_substitutions().language_tag(),
        Some("ZHT ")
    );
    assert_eq!(localized.encode("AB"), vec![0x00, 0x07, 0x00, 0x03]);

    // `zh-Hans` has no named LangSys and the default `locl` feature is
    // absent: no localized substitution.
    let simplified = TextEncoder::with_language(&embedder, "zh-Hans");
    assert_eq!(simplified.encode("AB"), vec![0x00, 0x02, 0x00, 0x03]);

    let vertical = TextEncoder::with_vertical(&embedder, true);
    assert_eq!(vertical.encode("A"), vec![0x00, 0x02]);

    // `locl` first (`2 -> 7`), then `vert` on the localized glyph
    // (`7 -> 8`).
    let vertical_localized =
        TextEncoder::with_vertical_and_language(&embedder, true, Some("zh-Hant"));
    assert_eq!(vertical_localized.encode("A"), vec![0x00, 0x08]);
    assert_eq!(
        TextEncoder::with_language(&embedder, "zh-Hant").encode_vertical("A"),
        vec![0x00, 0x08]
    );

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(path.parent().expect("temp dir"));
}

#[test]
fn embedder_subset_includes_localized_glyphs_and_tounicode() {
    let _guard = lock_registry();
    let gsub = locl_and_vertical_gsub();
    let path = temp_path("embed");
    write_font(&path, &build_font(&locl_font_spec(&gsub)));
    let mut embedder = Embedder::new(&path, Some("LoclEmbed")).expect("embedder loads");

    let substitutions = embedder.localized_substitutions("zh-Hant");
    assert_eq!(substitutions.language_tag(), Some("ZHT "));
    assert_eq!(substitutions.substitutions(), &BTreeMap::from([(2, 7)]));
    assert_eq!(embedder.localized_glyph_id("zh-Hant", 2), 7);
    assert_eq!(
        embedder.localized_glyph_id_for_codepoint("zh-Hant", u32::from('A')),
        7
    );
    assert_eq!(embedder.localized_glyph_id("zh-Hans", 2), 2);

    let embedded = embedder
        .embed_with_language(&[u32::from('A')], "zh-Hant")
        .expect("font embeds");
    assert_eq!(
        embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (2, 2), (7, 7)])
    );
    assert_eq!(embedded.subset_gid_to_cp.get(&7), Some(&0x0041));
    assert_eq!(embedded.widths.get(&7), Some(&650));
    assert_eq!(embedded.localized_substitutions, BTreeMap::from([(2, 7)]));
    assert!(String::from_utf8(embedded.to_unicode.clone())
        .expect("CMap is UTF-8")
        .contains("<0007> <0041>"));

    let face = ttf_parser::Face::parse(&embedded.subset_bytes, 0).expect("subset parses");
    assert_eq!(face.number_of_glyphs(), 10);
    let mut counter = Counter::default();
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(7), &mut counter)
        .is_some());
    assert!(counter.segments > 0);
    assert!(face
        .outline_glyph(ttf_parser::GlyphId(8), &mut Counter::default())
        .is_none());
    assert_eq!(
        embedder.subset_localized_gid_for_codepoint("zh-Hant", u32::from('A')),
        7
    );

    // Localized form plus vertical form are both retained and map back to
    // the base code point.
    let mut both = Embedder::new(&path, Some("LoclEmbed")).expect("embedder loads");
    let embedded = both
        .embed_with_variations_and_vertical_and_language(
            &[u32::from('A')],
            &[],
            true,
            Some("zh-Hant"),
        )
        .expect("font embeds");
    assert_eq!(embedded.gid_map.get(&8), Some(&8));
    assert_eq!(embedded.subset_gid_to_cp.get(&7), Some(&0x0041));
    assert_eq!(embedded.subset_gid_to_cp.get(&8), Some(&0x0041));
    let to_unicode = String::from_utf8(embedded.to_unicode.clone()).expect("CMap is UTF-8");
    assert!(to_unicode.contains("<0007> <0041>"), "{to_unicode}");
    assert!(to_unicode.contains("<0008> <0041>"), "{to_unicode}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(path.parent().expect("temp dir"));
}

#[derive(Default)]
struct Counter {
    segments: usize,
}

impl ttf_parser::OutlineBuilder for Counter {
    fn move_to(&mut self, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn line_to(&mut self, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn quad_to(&mut self, _x1: f32, _y1: f32, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn curve_to(&mut self, _x1: f32, _y1: f32, _x2: f32, _y2: f32, _x: f32, _y: f32) {
        self.segments += 1;
    }

    fn close(&mut self) {
        self.segments += 1;
    }
}

#[test]
fn glyph_measurer_exposes_localized_glyph_id_and_width() {
    let _guard = lock_registry();
    let gsub = locl_and_vertical_gsub();
    let path = temp_path("metrics");
    write_font(&path, &build_font(&locl_font_spec(&gsub)));
    Registry::reset();
    Registry::register_ttf("LoclMetricsFont", path.to_string_lossy().as_ref());
    let measurer = GlyphMeasurer::new("LoclMetricsFont");

    assert_eq!(measurer.localized_glyph_id("zh-Hant", 'A'), Some(7));
    assert_eq!(measurer.localized_glyph_id("zh-Hant", 'B'), Some(3));
    assert_eq!(measurer.localized_glyph_id("zh-Hans", 'A'), Some(2));
    // Glyph 7 has advance 650 units (font units per em 1000); base glyph 2
    // has 600.
    assert!((measurer.localized_advance_width("zh-Hant", 'A', 10.0) - 6.5).abs() < 1e-9);
    assert!((measurer.advance_width('A', 10.0) - 6.0).abs() < 1e-9);
    assert!((measurer.localized_advance_width("zh-Hans", 'A', 10.0) - 6.0).abs() < 1e-9);

    Registry::reset();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(path.parent().expect("temp dir"));
}

/// Lays out `text` in a horizontal block with `font_name` and `lang`.
fn layout_document(font_name: &str, text: &str, lang: &str) -> LayoutDocument {
    let style = TextStyle {
        font_name: font_name.to_string(),
        font_size: 10.0,
        writing_mode: WritingMode::LrTb,
        ..TextStyle::default()
    };
    let flowable = Flowable::Text(TextFlowable::new(
        vec![ParagraphRun::plain(text, 10.0)],
        style,
    ));
    layout_flowables(&master(), "body", &[flowable], document_info(lang), None)
}

fn body_glyph_font(document: &LayoutDocument) -> String {
    let page = &document.pages[0];
    let region = page
        .regions
        .iter()
        .find(|region| region.name == "body")
        .expect("body region");
    let Some(BoxItem::TextBlock(block)) = region.items.first() else {
        panic!("expected text block");
    };
    let run = block
        .lines
        .iter()
        .flat_map(|line| line.items.iter())
        .find_map(|item| match item {
            arrolio::psm::Run::TextRun(run) => Some(run),
            _ => None,
        })
        .expect("text run");
    run.font.clone()
}

#[test]
fn psm_document_lang_renders_localized_glyph_and_tounicode() {
    let _guard = lock_registry();
    // Glyph 7 is '漢' (U+6F22); `ZHT ` `locl` maps 7 -> 8; default `vrt2`
    // maps 8 -> 9.
    let gsub = build_gsub(
        &[
            GsubFeatureDef {
                tag: "locl",
                lookups: &[0],
            },
            GsubFeatureDef {
                tag: "vrt2",
                lookups: &[1],
            },
        ],
        &[GsubScriptDef {
            tag: "hani",
            default_features: &[1],
            lang_systems: &[GsubLangSysDef {
                tag: "ZHT ",
                features: &[0],
            }],
        }],
        &[
            gsub_lookup_table(1, &[gsub_single_array(&[7], &[8])]),
            gsub_lookup_table(1, &[gsub_single_array(&[8], &[9])]),
        ],
    );
    let spec = FontSpec {
        number_of_h_metrics: 10,
        extra_glyphs: 3,
        gsub: Some(&gsub),
        extra_cmap: &[(0x6F22, 7)],
        ..FontSpec::default()
    };
    let path = temp_path("psm-lang");
    write_font(&path, &build_font(&spec));
    Registry::reset();
    Registry::register_ttf("LoclE2E", path.to_string_lossy().as_ref());

    let document = layout_document("LoclE2E", "漢", "zh-Hant");
    let font_name = body_glyph_font(&document);
    let pages = lower_psm(&document);
    let media = document.pages[0].media_box;
    let mut font_paths = BTreeMap::new();
    font_paths.insert(font_name, path.to_string_lossy().into_owned());
    let options = RenderOptions {
        font_paths,
        lang: Some(document.document.lang.clone()),
        ..RenderOptions::default()
    };
    let bytes = render_pdf_with_options(&pages[0], media.width, media.height, &options)
        .expect("renders localized PDF");
    let again = render_pdf_with_options(&pages[0], media.width, media.height, &options)
        .expect("renders localized PDF again");
    assert_eq!(bytes, again, "rendering is deterministic");

    let content = content_stream(&bytes);
    assert!(
        content.contains("<0008>"),
        "localized glyph missing:\n{content}"
    );
    assert!(
        !content.contains("<0007>"),
        "base glyph should not be encoded:\n{content}"
    );
    let to_unicode = to_unicode_stream(&bytes);
    assert!(to_unicode.contains("<0008> <6F22>"), "{to_unicode}");
    assert!(String::from_utf8_lossy(&bytes).contains("/Lang"));

    // `zh-Hans` does not select the `ZHT ` LangSys and the default LangSys
    // has no `locl`: the base glyph is encoded instead.
    let simplified_document = layout_document("LoclE2E", "漢", "zh-Hans");
    let simplified_pages = lower_psm(&simplified_document);
    let mut simplified_paths = BTreeMap::new();
    simplified_paths.insert(
        body_glyph_font(&simplified_document),
        path.to_string_lossy().into_owned(),
    );
    let simplified_options = RenderOptions {
        font_paths: simplified_paths,
        lang: Some(simplified_document.document.lang.clone()),
        ..RenderOptions::default()
    };
    let simplified = render_pdf_with_options(
        &simplified_pages[0],
        media.width,
        media.height,
        &simplified_options,
    )
    .expect("renders simplified PDF");
    assert_ne!(bytes, simplified);
    let simplified_content = content_stream(&simplified);
    assert!(
        simplified_content.contains("<0007>"),
        "base glyph missing:\n{simplified_content}"
    );
    let simplified_to_unicode = to_unicode_stream(&simplified);
    assert!(simplified_to_unicode.contains("<0007> <6F22>"));

    Registry::reset();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(path.parent().expect("temp dir"));
}

#[test]
fn no_language_or_horizontal_runs_keep_base_glyphs() {
    let _guard = lock_registry();
    let gsub = locl_and_vertical_gsub();
    let path = temp_path("no-lang");
    write_font(&path, &build_font(&locl_font_spec(&gsub)));
    let mut embedder = Embedder::new(&path, Some("LoclNoLang")).expect("embedder loads");
    let embedded = embedder.embed(&[u32::from('A')]).expect("font embeds");
    assert_eq!(
        embedded.gid_map,
        BTreeMap::<u16, u16>::from([(0, 0), (2, 2)])
    );
    assert!(embedded.localized_substitutions.is_empty());
    assert_eq!(TextEncoder::new(&embedder).encode("A"), vec![0x00, 0x02]);
    assert_eq!(
        TextEncoder::with_language(&embedder, "en").encode("A"),
        vec![0x00, 0x02]
    );

    // An unmapped language and a plain horizontal render encode the base
    // glyph; only the catalog `/Lang` differs.
    let document = layout_document("LoclNoLang", "A", "en");
    let media = document.pages[0].media_box;
    let page = lower_psm(&document);
    let mut font_paths = BTreeMap::new();
    font_paths.insert(
        "LoclNoLang".to_string(),
        path.to_string_lossy().into_owned(),
    );
    let render = |lang: Option<&str>| {
        let options = RenderOptions {
            font_paths: font_paths.clone(),
            lang: lang.map(str::to_string),
            ..RenderOptions::default()
        };
        render_pdf_with_options(&page[0], media.width, media.height, &options).expect("renders PDF")
    };
    let plain = render(None);
    let with_en = render(Some("en"));
    assert_eq!(content_stream(&plain), content_stream(&with_en));
    assert_eq!(to_unicode_stream(&plain), to_unicode_stream(&with_en));
    let content = content_stream(&plain);
    assert!(content.contains("<0002>"), "{content}");
    assert!(!content.contains("<0007>"), "{content}");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(path.parent().expect("temp dir"));
}
