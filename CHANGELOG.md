# Changelog

All notable changes to `arrolio` will be documented in this file.

## [Unreleased]

### Added — 2026-12-20 (OIML r060/1 parity round 3, design #45/#47)

- Adapter/flow: forced `\n` line breaks preserved through text
  splitting, heading xref/stem text extraction, empty `fmt-link`
  fallback and formatted copy de-duplication, list/note baseline-aligned
  scaled markers with margins, spurious heading gaps and note body
  spacing.
- Flowables/engine: table cell top padding and vertical centering
  (`TableFlowable::cell_padding_top`/`with_cell_padding_top`/
  `vertical_padding`/`top_padding`), group/figure split preserves child
  order and moves to a fresh page when no child fits; OIML spacing
  calibration (line height 1.2, margins, centered table captions).
- Parity: page 4 75.2% → 100%, page 12 63.3% → 84.3%, page 24
  67.9% → 83.8%, page 25 83.9% → 97.2%, page 26 57.2% → 72.7%;
  overall 82.94% (pixel 95.97%, 28/28 pages, diagnostics 0) — page 8
  note now moves whole across the page break instead of splitting by
  bullet. Parity gate default threshold raised to 0.82.

### Added — 2026-12-20 (precompiled packages for every runtime, #55 / #35–#45)

- `arrolio::ffi`: JSON-level FFI layer shared by all bindings —
  `CallOptions`, `Session`, and in-memory `flavor` sources for
  filesystem-less runtimes; `layout_json`, `pps_json`, `diagnostics_json`,
  `content_json`, `render_pdf`, `render_svg_pages`, `render_html`,
  `render_epub`, `validate_json`, `detect_dialect`,
  `format_model_language`.
- Cargo features: `ruby` (magnus 0.9 → `Arrolio::Native` raw module
  functions) and `wasm` (wasm-bindgen exports; libleptris compiled in from
  `LEPTRIS_SRC_PATH`; `.github/wasm-shim/unistd.h` supplies `getcwd` for
  libleptris ≥ 1.9.470).
- `arrolio-ffi` crate: C-ABI cdylib (`libarrolio.{so,dylib,dll}`),
  `include/arrolio.h`, one-shot JSON entry points and the
  `ArrolioPipeline` handle, thread-local last-error, panic guard; C and
  C++ smoke examples and the `c-abi` CI job.
- `ConfigDrivenPipeline::from_sources` loads flavor configuration from
  in-memory YAML/JSON (WebAssembly and the FFI `flavor` option).
- Python package `python/` (`arrolio`): ctypes wrapper over the vendored
  libarrolio cdylib, `Pipeline` handle and pytest suite; `python-wheels.yml`
  (manylinux x64/arm64, musllinux aarch64, macOS universal2,
  win_amd64/arm64) and `python-publish.yml` (trusted publishing + published
  wheel audit).
- TypeScript package `ts/` (`arrolio-ts` over `@arrolio/wasm`):
  checksum-verified wasm bootstrap and camelCase engine API, node:test
  suite, `ts.yml` and `ts-publish.yml`.
- Workflows copied/adapted from parsanol: `ruby-ffi.yml`, `wasm.yml`,
  `wasm-publish.yml` (`@arrolio/wasm`, npm OIDC, Node smoke),
  `release.yml` + `release-plz.toml` (crates.io + website dispatch),
  `release-binary.yml` (CLI, cdylib and header for Linux x64/arm64, macOS
  arm64/x64 and Windows x64).
- `.github/scripts/build-libleptris-static.sh`: static PIC libleptris for
  any target (rb-sys-dock per-target toolchain env, MSVC native, macOS
  universal, Linux cross), used by every precompiled build;
  `.github/scripts/wasm_smoke.mjs` and `prepare_wasm_package.mjs`.

### Added — 2026-12-20 (OIML r060/1 parity round 2, design #45/#47)

- Parity: overall text similarity 72.52% → 84.43% (pages 28/28,
  pixel diff 96.61%, renderer diagnostics 15 → 0).
- Adapter: `math_text` selector (AsciiMath fallback; visible text
  preferred), multi-predicate XPath metadata selectors (e.g. language-
  specific titles). Flow rules: `toc.max_depth`, `toc.exclude_titles`,
  `heading.number_gap`, `list.marker_scale`, `bibliography.marker_width`,
  `when: <key>_present` conditions, cover entry `align`.
- Flowables/engine: `HeadingFlowable.number_gap`/`with_number_gap`,
  `ListFlowable.marker_scale`/`with_marker_scale`, bibliography bracketed
  tag splitting, footnote bottom-area reservation, heading title
  whitespace normalization, zero-width-space heading gap, Knuth–Plass
  whitespace run metrics preservation.
- Parity gate default threshold raised to 0.8; 8 new tests; full suite
  at 850 passed, 1 ignored.

### Added — 2026-12-20 (OIML r060/1 parity gate + engine parity fixes, design #45/#47)

- `tests/oiml_parity.rs`: parity gate over the local OIML r060/1
  presentation XML and reference PDF (env-overridable paths and
  threshold; clean skip when unavailable), Rust-loadable OIML flavor
  fixture `tests/fixtures/flavors/oiml/`.
- Engine: `LayoutOptions { retry_split_tail }`,
  `layout_flowables_with_context_and_options`, `overlay_toc_lines`
  Ruby-compatible ToC overlay mode selected by
  `flow_rules.toc.mode: overlay`; split-tail continuation.
- Parity: overall text similarity 38.98% → 72.52%; pages 30→28
  (reference 28/28); pixel diff 95.52%; layout JSON diffs 52,406 →
  17,822; PSM overflow diagnostics 25 → 0.
- Full suite at 842 passed, 1 ignored.

### Added — 2026-12-20 (veraPDF conformance gate: 4/4f/4e/ua2/wt1r/wt1a, design #23/#45)

- `harness::verapdf`: `verapdf_available`, `VeraPdfReport`,
  `validate_file`/`validate_bytes` (JSON profile report parsing),
  `flavour_for(PdfConformance)`.
- `tests/verapdf_gate.rs`: tagged sample PDF (H1/P/H2/Link structure,
  embedded font, metadata, outline, link annotation) validated against
  veraPDF 1.30.0 for all six profiles — all PASS.
- Renderer compliance fixes: deterministic trailer `/ID`; no `/Info`
  for PDF/A-4; annotation `/F 4`; PDF/A-4f embedded `arrolio.txt`;
  `/Tabs /S`; link `/StructParent` + parent tree + `OBJR`; UA-2/WTPDF
  outline destinations with `/SD` structure destinations; hanology PDF
  digests regenerated.
- Full suite at 841 passed, 1 ignored.

### Added — 2026-12-20 (publication issue → PSM/PDF pipeline, design #31 PDF acceptance)

- `publication_flow`: `issue_flowables`, `layout_issue(_with_context/
  _with_max_passes)`, `render_issue_pdf(_with_options)`,
  `IssueFlowPlan`/`IssueLayout`/`TocEntry` — cover, masthead, TOC with
  section groups and resolved page numbers (multi-pass), section
  dividers, article open (kicker/title/subtitle/byline with affiliation
  superscripts, abstract, keywords, DOI, citation), article bodies
  (paragraphs, inline runs, subsections, lists, tables, notes,
  examples, figures, pull quotes/sidebars/callouts, column breaks,
  references, footnote markers), two-column bodies, running heads and
  folios, per-article anchors.
- `facade::layout_publication`, `facade::render_publication_pdf`.
- 9 tests in `tests/publication_pdf.rs`; full suite at 839 passed,
  1 ignored.

### Added — 2026-12-20 (classical TC hanology corpus sample + gate, design #29/#28)

- Hanology corpus `classical` sample (CHAM + adapted content,
  `zh-Hant`): `classical` page template with `tb_rl` character grid,
  12 columns, double 版框 frame, 11 界行 column rules, 魚尾, 版心,
  書眉, 牌記; `proper_name` (`side_line: left`) and `emphasis` styles
  producing vertical `RunDecoration`s.
- `layout_spec`: `PageTemplate` parses `columns` and `furniture`;
  `ConfigDrivenPipeline::page_master(Option<&str>)` selects named page
  templates; CHAM adapter accepts `textBlocks[*].spans`
  `{role,start,end}` → styled `Inline::Span` runs.
- 3 new tests (furniture/decorations/PDF gate, span conversion, page
  template parsing) with classical goldens; full suite at 830 passed,
  1 ignored.

### Added — 2026-12-20 (GSUB locl language-localized substitution, design #16/#28)

- `gsub`: `LocalizedSubstitutions` (`from_font`, `from_ttf_face`,
  `from_gsub_table`, `from_gsub_table_for_language`, `substitute`,
  `language_tag`) and `language_system_tag` BCP-47 → OpenType mapping
  (`ZHT `, `ZHS `, `ZHH `, `JAN `, `KOR `) with named/default LangSys
  and DFLT fallback; shared SingleSubst/Extension/chained lookup core.
- `font_embed`: `EmbedOptions`, `embed_with_options`/`embed_with_language`,
  `Embedder::localized_*`, `TextEncoder::with_language` (locl before
  vert/vrt2), localized glyphs in subsets and ToUnicode.
- `fontmetrics`: localized glyph ids and advance widths.
- `render_pdf`: `RenderOptions.lang`, document/run language drives
  locl embedding and encoding; catalog `/Lang`; pipeline forwards
  document lang into metadata.
- 9 tests in `tests/locl_substitution.rs`; full suite at 827 passed,
  1 ignored.

### Added — 2026-12-20 (dictionary hyphenation with Liang patterns, design #15)

- `hyphenation`: Knuth–Liang pattern algorithm — `Hyphenator`
  (`from_patterns`, `from_tex_file`, `hyphenate`, `hyphenate_word`,
  minima), exceptions, global language registry
  (`register_patterns`, `register_hyphenator`, `hyphenator`,
  `hyphenate`).
- `hyphenate`/`hyphenation_lang` style plumbing (YAML `hyphenate`,
  `hyphenation_lang`; CSS `hyphens: auto|manual|none`) through
  `common::Style`, `Definition`, `TextStyle`, `ParagraphRun`.
- Line breaking: `BreakKind::Hyphen` opportunities, hyphen width in
  line metrics, hyphen insertion on break in greedy and Knuth–Plass
  (penalty) layouts; Latin words only, CJK untouched.
- 10 tests in `tests/hyphenation.rs`; full suite at 818 passed,
  1 ignored.

### Added — 2026-12-20 (OpenType pair kerning, design #15)

- `gpos::Kerning`: GPOS `kern` feature parser (ScriptList/FeatureList/
  LookupList, PairPos Format 1 and 2, ExtensionPos, ValueRecord field
  skipping, chained lookups) plus legacy `kern` Format 0 fallback.
- `fontmetrics`: `TrueTypeMetrics::kerning`/`kern_pair`, `AfmMetrics`
  `KPX` pair kerning, `Metrics::kern_pair`, `GlyphMeasurer::kern`.
- `font_kerning` style plumbing (YAML `font_kerning`/`font-kerning`,
  CSS/FO) through `common::Style`, `Definition`, `TextStyle`,
  `ParagraphRun`; pair kerning in horizontal/Knuth–Plass/vertical
  measurement and PSM advances (including justified lines).
- 10 tests in `tests/kerning.rs`; full suite at 808 passed, 1 ignored.

### Added — 2026-12-20 (SVG vertical/rotated text rendering, design #17/#24)

- `render_svg`: non-horizontal glyph runs (`ttb` upright, `Rotated`)
  emit one `<text>` per run with `transform="translate(x y) rotate(±90)"`
  derived from the PDF text-matrix frame converted to y-down SVG; glyph
  advances via `x`/`y` position lists, per-glyph offsets inverse-rotated
  into the run frame, uniform offsets folded into the translation;
  horizontal output unchanged.
- 7 tests in `tests/svg_vertical_text.rs`; full suite at 798 passed,
  1 ignored.

### Added — 2026-12-20 (CJK inter-character justification, design #15/#21/#13)

- Engine PSM emission (`to_psm_block`, `to_psm_vertical_block`):
  justified non-final lines without ASCII spaces distribute positive
  slack across inter-character gaps (every glyph advance except the
  last); lines with ASCII spaces keep space-stretch; vertical runs
  also support word-space stretch; multi-run offsets track accumulated
  stretch.
- 11 tests in `tests/cjk_justification.rs`; full suite at 791 passed,
  1 ignored.

### Added — 2026-12-20 (vertical text column splitting across pages, design #17)

- `textlayout::vertical`: `VerticalLayout::column_slice` and
  `collect_column_runs` (reconstruct runs from columns in reading
  order); `TextFlowable::with_runs`.
- Engine: `place_vertical` emits the columns that fit the remaining
  usable body width per page and continues the remaining columns on
  fresh pages (`continues_from_previous`, stream fragments) until all
  columns are placed; unsplittable single tall columns keep
  ARO-ENGINE-001; horizontal flow unchanged.
- 9 tests in `tests/vertical_fragmentation.rs` plus updated
  overflow-split test; full suite at 780 passed, 1 ignored.

### Added — 2026-12-20 (font fallback chain + CJK glyph coverage, design #16)

- `fontmetrics`: `has_glyph` coverage queries; `resolve_font_for_char`;
  fallback-aware `GlyphMeasurer` (`new_with_fallbacks`,
  `with_fallbacks`, `fallback_font_names`).
- `font_fallbacks` on `style::Definition` (YAML list or comma-separated
  `font_fallbacks`/`font-fallbacks`), `common::Style`, `TextStyle`,
  `ParagraphRun`; CSS `font-family` lists populate primary + fallbacks;
  flow builder projection; `TextStyle::measurer`.
- Per-character fallback measurement in horizontal, Knuth–Plass and
  vertical layout; engine splits PSM runs by resolved font (horizontal
  and vertical); config pipeline collects fallback fonts for embedding.
- 7 tests in `tests/font_fallback.rs` (synthetic disjoint-coverage
  fonts, measurement, run splitting, PDF embedding of both fonts);
  full suite at 771 passed, 1 ignored.

### Added — 2026-12-20 (annotation lane details: marker, 雙行小注, marks, annotation stream, design #27)

- `annotation_lanes::render_annotations`: numbered marker glyphs for the
  `marker` lane (horizontal superscript, vertical right-side; explicit
  marker ids or deterministic ordinals); vertical `inline_after`
  annotations split into two sub-column blocks (`ann-{id}-c1`/`c2`,
  `annotation_column_text_block_id`); `marks` lane per-glyph mark blocks
  (`params.mark`, default `○`); `annotation` lane bodies appended to the
  page annotation/footnote region with collision stacking.
- PPS lowering associates sub-column blocks with their placed
  annotation (Note spans/layers); hanology goldens regenerated for split
  sub-column blocks.
- 5 tests added to `tests/annotation_rendering.rs`; full suite at 764
  passed, 1 ignored.

### Added — 2026-12-20 (CLI output formats, diff, PPS command, differential harness, design #24/#44/#46)

- `arrolio render --format pdf|svg|html|epub` (svg page previews,
  fixed-layout HTML/EPUB from PSM); new `arrolio pps <layout.json>`
  command (PSM JSON → PPS, optional lowering diagnostics) and
  `arrolio diff <expected.json> <actual.json>` (canonical JSON
  structural diff, exit 1 on differences).
- `facade::render_svg_pages`, `render_fixed_layout_html`,
  `render_fixed_layout_epub`; `diff::DiffKind::as_str`.
- `harness::differential`: `compare_json_text`, `compare_layout_json`,
  `DifferentialReport`, `differential_report` (layout/optional PPS/
  diagnostics comparison, oracle expected vs ours actual); README
  usage with the `ARROLIO_ORACLE_DIR`-gated oracle test.
- 12 new CLI/differential tests (1 oracle-gated ignored); full suite at
  759 passed, 1 ignored.

### Added — 2026-12-20 (IDML front end + export first slice, design #20)

- `zip`: minimal deterministic `write_zip` (stored, fixed timestamp,
  sorted entries) and `read_zip` (EOCD/central directory, stored and
  deflate entries, CRC/size checks, typed `ModelError::Zip` errors).
- `idml`: `parse_idml` (designmap, Stories, Spreads, Styles, Fonts,
  Preferences via leptris DOM) → `IdmlDocument { content, layout_spec,
  diagnostics }`; `to_idml`/`IdmlDocument::export_idml` deterministic
  package export; `IDML_MIMETYPE`; new `DiagnosticStage::FrontendIdml`
  and ARO-IDML-001…005 codes; `epub` delegates to shared `zip::write_zip`.
- 7 tests in `tests/idml.rs`; full suite at 746 tests.

### Added — 2026-12-20 (classical page furniture 古籍版式, design #28)

- LayoutSpec: `PageMaster.furniture: Option<ClassicalFurniture>` with
  `FrameSpec` (版框, double border), `ColumnRulesSpec` (界行),
  `FishTailSpec`/`LeafCenterSpec` (魚尾/版心), `RunningHeadSpec` (書眉,
  `{title}`/`{volume}`/`{page}`), `ColophonSpec` (牌記).
- `furniture` emitter: resolves the spec into per-page PSM `Path`/text
  block items (ids `pg{n}-furniture-*`) appended to the body region;
  `render_svg` stroke-only paths now emit `fill="none"`; LayoutSpec
  language and `schemas/layoutspec.schema.json` updated with fixtures.
- 8 tests in `tests/classical_furniture.rs`; full suite at 739 tests.

### Added — 2026-12-20 (vertical decorations + per-glyph offsets in PDF/SVG, design #28/#17)

- `render_pdf`: per-glyph offsets applied to glyph `Tm` translations
  (uniform and per-glyph lists; `ARO-RENDERER-005` only for unmappable
  list lengths); decorations (`underline`, `overline`, `side-line`,
  `emphasis-dot`, `wavy`) drawn in the run's text-space frame for
  upright vertical (`ttb`) and rotated runs, with vertical side-line
  left/right and emphasis-dot sides; horizontal output unchanged.
- `render_svg`: decoration drawing (`line`/`circle`/`polyline`) and
  per-glyph/uniform offsets mapped through the orientation frame.
- 12 tests in `tests/vertical_decorations.rs`; full suite at 731 tests.

### Added — 2026-12-20 (magazine/academic page constructs + templates, design #31)

- `publication_layout`: `PageLayout`, `PageTemplate`, `PublicationLayout`,
  `ResolvedTemplate`, `TocOptions` — data-driven templates from
  `PublicationSpec.templates`, content-type `columns`/`spans`/
  `page_template` (`template` alias), issue furniture templates
  (cover/masthead/toc/section-divider), generated CSS (`@page` verso/
  recto running heads and folios, multi-column bodies with rules and
  balancing, `column-span: all`, drop cap, kicker/byline/pull-quote/
  sidebar, TOC leaders with `target-counter`).
- `render_html`: cover, masthead, TOC groups, section dividers, article
  open (kicker/subtitle/byline with affiliations and superscripts/
  abstract/keywords/DOI citation line), drop cap, pull quotes, sidebars,
  callouts, column breaks, references, per-article `lang`; new
  `render_publication_html_with`/`render_publication_body_with`.
- Bulletin 2024/01 sample fixture and 6 tests in `tests/magazine_layout.rs`;
  full suite at 719 tests.

### Fixed — 2026-12-20 (font subsystem test isolation)

- `tests/font_subsystem.rs`: tests that read or mutate the process-global
  metrics registry are serialised by a mutex so the registry test's
  temporary `Times-Roman` registration cannot race the vertical-metrics
  fallback assertions.

### Added — 2026-12-20 (annotation text rendering + PPS lowering/layers, design #27/#28)

- `content::annotation_plain_text`/`inlines_plain_text`;
  `annotation_lanes::render_annotations` appends deterministic
  `ann-{id}` PSM text blocks per placed annotation (lane geometry,
  `size_ratio`, greedy wrapping, Ttb vertical segmentation);
  `LayoutDocument::append_region_item`;
  `ConfigDrivenPipeline::render_annotations` and
  `annotation_layer_resources`.
- PSM `TextBlock.layer` (optional); PPS lowering wraps layered blocks in
  balanced `BeginLayer`/`EndLayer`, emits
  `BeginAnnotation(Note)`/`EndAnnotation`, populates layer resources;
  new diagnostics `ARO-CONTENT-023`, `ARO-PSM-004`; `AnnotationOpKind::Note`.
- Hanology corpus gate now renders annotations through the library and
  asserts Note spans, layers/OCG, Ttb runs; goldens regenerated.
- 6 tests in `tests/annotation_rendering.rs`; full suite at 713 tests.

### Added — 2026-12-20 (hanology acceptance corpus + golden gate, design #29)

- Corpus fixtures `crates/arrolio/tests/fixtures/hanology/`: 靜夜思
  (poetry), 老子第一章 (scholar layers 王弼/河上公 + translation),
  鹽鐵論本議 (文學/大夫 speaker layers) as CHAM JSON, adapted content
  JSON, vertical `tb_rl` flavor with character grid and annotation
  lanes, golden `layout.json` and PDF digests.
- `annotation_lanes`: vertical-writing-aware annotation geometry
  (`vertical_base_rect`, `vertical_lane_rect`): `over`/`marker`
  right, `under`/`interlinear`/`side-line` left, `inline_after` below
  along the column.
- `tests/hanology_corpus.rs` gate (6 tests): content adapter parity,
  golden layout + PDF digest comparisons (regenerate with
  `ARROLIO_UPDATE_GOLDEN=1`), vertical block direction/orientation and
  right-to-left column progression, lane/layer placement, OCG layers,
  deterministic PDF/SVG bytes; full suite at 707 tests.

### Added — 2026-12-20 (publication model + configurable content-type taxonomy, design #30)

- `publication` module: `ContentType`, `ContentTypeRegistry` (builtin
  taxonomy article/editorial/column/news/interview/report/booknotice/
  errata/foreword/introduction plus aliases; `from_publication_spec`,
  `register`, `apply_spec`, `resolve`, `classify`),
  `validate_publication` (structure, unknown kinds, required fields,
  duplicate ids, languages, page-range gaps/overlaps/inversions,
  issue-range bounds), `apply_publication_hierarchy`; new diagnostic
  codes ARO-CONTENT-006…022.
- `layoutspec::ContentTypeSpec` extended with optional `label`,
  `requires_title`, `requires_byline`, `toc`, `aliases`.
- `render_html::render_publication_html`/`render_publication_body`
  (masthead, sections, article kicker/title/subtitle/byline/abstract/
  keywords/DOI, bodies) and publication rendering in the reflowable/
  EPUB path; `style::parse_yaml`/`serialize_yaml`.
- Bulletin issue fixture and 11 tests in `tests/publication_model.rs`;
  full suite at 701 tests.

### Added — 2026-12-20 (configurable HierarchySchema consumption, design #32)

- `hierarchy` module: `apply_to_content`, `apply_to_blocks`,
  `apply_content_hierarchy`, `apply_to_document`, `format_label`,
  `effective_hierarchy`, `level_for`, `toc_included`;
  `Content::apply_hierarchy`. Assigns `level_name`, sibling `index` and
  hierarchical `label` (prefix/suffix; numbering styles decimal, chinese,
  roman, alpha, none, structured `{style, sep}`).
- Wiring: `LayoutSpec.hierarchy` applied by the flow builder to heading
  numbers; `layout_spec::LayoutSpec` hierarchy field/`with_hierarchy`
  and YAML loader; HTML/EPUB `data-level-name`/`data-label` attributes,
  labels in headings/TOC/nav and `toc: false` filtering (HTML, EPUB,
  PSM ToC); `facade::content_from_xml` applies flavor hierarchy.
- 15 tests in `tests/hierarchy_schema.rs`; full suite at 690 tests.

### Added — 2026-12-20 (eikogram layer/OCG op, design #37)

- PPS: `Op::BeginLayer { layer, name }`, `Op::EndLayer { layer }`,
  `Resources.layers: BTreeMap<String, LayerResource>` (`name`,
  `default_visible`) and `wrap_in_layer`; PPS language parse/print and
  `schemas/pps.schema.json` updated.
- PDF: `/Type /OCG` objects and catalog `/OCProperties`
  (`/OCGs`, `/Order`, `/ON`, `/OFF`), page `/Properties` and
  `/OC /MCn BDC … EMC` wrappers with balanced nesting.
- SVG and fixed-layout HTML layer groups (`data-layer`,
  `data-layer-name`).
- 8 tests in `tests/pps_layers.rs`; full suite at 675 tests.

### Added — 2026-12-20 (vertical writing slice 3: kinsoku, punctuation compression, Han–Latin spacing, Chinese numerals)

- `textlayout::kinsoku`: `line_start_prohibited`, `line_end_prohibited`,
  `break_allowed`, `filter_cuts`; break opportunities in greedy,
  Knuth–Plass and vertical layout remove kinsoku-violating breaks.
- `textlayout::cjk`: CJK punctuation classification,
  adjacent-mark and line-end punctuation compression, Han–Latin
  autospace (`AUTOSPACE_EM` = 1/4 em) folded into line measurement,
  PSM advances and natural widths; opt-in `text_autospace` through
  `common::Style`, `style::Definition`, `TextStyle`, CSS
  (`text-autospace: ideograph-alpha|none`) and FO.
- `textlayout::vertical::vertical_punctuation_offset` with vertical
  punctuation placement in PSM (per-glyph offsets folded into PPS
  baselines).
- `numerals::chinese_numeral` plus `chinese`/`cjk` counter styles
  in `resolver::format_counter` and page furniture.
- 10 tests in `tests/cjk_typography.rs`; full suite at 667 tests.

### Added — 2026-12-20 (vertical writing slice 2: vertical metrics, vert/vrt2, text-orientation, tate-chu-yoko)

- `gsub`: OpenType `vert`/`vrt2` glyph substitution parser
  (`VerticalSubstitutions`, `vrt2` preferred, DFLT fallback,
  SingleSubst format 1/2, Extension type 7, chained lookups).
- `font_embed`: vertical embedding/subsetting
  (`vertical_substitutions`, `vertical_glyph_id*`, `embed_vertical`,
  `embed_with_variations_and_vertical`, `TextEncoder::with_vertical`);
  substituted glyphs join the subset and ToUnicode; `fontmetrics`
  exposes `vertical_glyph_id`.
- `textlayout::vertical`: `VerticalMeasure` uses vmtx vertical advances
  for upright glyphs and horizontal widths for rotated runs;
  `VerticalLayoutOptions`, `layout_vertical_with`, `vertical_advance`,
  `tcy_cell_advance`, `orientation_for_character`,
  `orientation_for_text_with`, `segment_runs_with`.
- `common::TextOrientation` (mixed/upright/sideways) and
  `common::TextCombineUpright` (all / digits N) wired through
  `style::Definition`, `TextStyle`, CSS (`text-orientation`,
  `text-combine-upright`), XSL-FO and `common::Style`.
- Tate-chu-yoko: 2–4 digit groups become one upright em cell, marked in
  PSM run style `text_combine_upright`; `render_pdf` encodes upright
  Ttb runs with vertical substitution and retains vertical glyphs.
- 14 tests added (`tests/vertical_fonts.rs`, extended
  `tests/vertical_writing.rs`, `tests/css.rs`, `tests/fo.rs`);
  full suite at 657 tests.

### Added — 2026-12-20 (vertical writing first slice)

- `textlayout::vertical` (UAX #50): `upright` default
  orientation classification, `segment_runs` (splits runs into
  homogeneous upright/rotated segments), `orientation_for_text`,
  `layout_vertical` reusing the line breaker with a column length
  measure and `tb_rl`/`tb_lr` column progression.
- `WritingMode::from_name`/`as_str`; `style::Definition.writing_mode`
  (YAML `writing_mode`/`writing-mode`, parent resolution, `to_map`);
  `TextStyle.writing_mode` projected from `Definition` and the FO style.
- Engine: vertical `Text`/`Heading` flowables lay out into PSM
  `TextBlock`s of column `Line`s with `direction: ttb`, per-run
  `Orientation`, TTB baselines, block style `writing_mode`, anchors; the
  page flow reserves the columns' horizontal strip at the body's right
  (`tb_rl`) or left (`tb_lr`) edge; horizontal layout unchanged.
- 9 tests in `tests/vertical_writing.rs`; full suite at 643 tests.

### Added — 2026-12-20 (vertical font metrics and IVS support)

- `TrueTypeMetrics`/`Metrics`/`GlyphMeasurer`: vertical metrics —
  `vertical_ascender`, `vertical_descender`, `vertical_height`,
  `vertical_advance` (via `vhea`/`vmtx`), with horizontal/em fallbacks.
- `font_embed`: `VerticalMetrics` (1000-unit PDF space advances and
  `VORG` origins) on `EmbeddedFont`; subsets copy `vhea`/`vmtx`/`VORG`;
  `Embedder::vertical_advance`.
- Ideographic Variation Sequences: raw cmap format 14 parser in
  `font_tables` (selector records, default/non-default UVS);
  `Embedder::glyph_id_for_variation`,
  `glyph_id_for_codepoint_with_variation`, variation-aware subsetting
  and `embed_with_variations`, format 14 rebuilt in subset cmap,
  `EmbeddedFont.subset_variation_to_gid`; `TextEncoder` consumes
  base + variation selector as one glyph; surrogate-pair ToUnicode.
- 4 tests added (synthetic vertical tables and cmap format 14); full
  suite at 634 tests.

### Added — 2026-12-20 (annotation lane placement pass)

- `arrolio::annotation_lanes::place_annotations` (re-exported as
  `arrolio::place_annotations`): takes a mutable `LayoutDocument`, a
  `content::Content` and a `LayoutSpec`; resolves content annotation
  targets (CharRange/NodeRef/VerseRange/TextQuote/Marker) against PSM
  anchors and computes lane geometry per `LayoutSpec.annotation_lanes` /
  `LaneRegistry`: over, under, inline_after, margin, marks,
  interlinear, marker, side-line, annotation; collision policies
  (stack/shift/overlap/drop); size_ratio/gap/orientation.
- Diagnostics for unresolved targets (`ARO-CONTENT-001/003/005`,
  `ARO-PSM-002`); layer/id passthrough; `continuation: Some(false)`.
- Pipeline wiring: `ConfigDrivenPipeline::place_annotations`,
  `facade::layout_flavor_with_content`.
- 10 tests in `tests/annotation_lanes.rs`; full suite at 630 tests.

### Added — 2026-12-20 (XSL-FO 1.1 front end coverage)

- `arrolio::fo`: page master properties (size/landscape, margins, bleed,
  marks, region extent/display-align/precedence, columns) and
  `fo:page-sequence-master` single/repeatable/alternatives → pseudo
  page masters; page sequences with `PageSequenceStart`, static
  content templates, titles, language/country, bookmarks.
- Flowables: styled `fo:inline` runs, `fo:basic-link`, page numbers /
  citations, dot leaders, `fo:footnote`, markers,
  `fo:list-block`, `fo:table` (columns/widths, header/body,
  colspan/rowspan, alignment, caption, footnotes),
  `fo:external-graphic`, `fo:instream-foreign-object`,
  `fo:block-container` (absolute → PositionedBlock), `fo:wrapper`;
  `FoCompile.flowables` is now `Vec<Flowable>`.
- Properties: keep/break/widows/orphans, line-height, text-indent,
  space-before/after with min/max/optimum/conditionality, margins,
  borders/padding, background, colour, decoration, font weight/style,
  text-transform, writing-mode, vertical-align, initial-property-set,
  id anchors.
- 11 tests in `tests/fo_extended.rs`; full suite at 620 tests.

### Added — 2026-12-20 (UAX #14 line breaking, CJK/kinsoku, UAX #9 bidi)

- `textlayout::break_opportunities` now derives soft breaks from
  UAX #14 (`unicode-linebreak`) over the concatenated run text with
  char→(run, offset) mapping; CJK ideographs break between each other
  and kinsoku prohibitions come from UAX #14 classes; Knuth-Plass splits
  word pieces at UAX #14 cuts (plus overfull forced-break demerit fix).
- `text_direction`: `base_direction` (P2/P3), `paragraph_levels`,
  `visual_order`; new `textlayout::bidi` resolving paragraph base
  direction, splitting placed runs at level boundaries, visual run
  ordering (L1/L2) and `ParagraphRun.direction`; `greedy_layout_with_direction`
  / `knuth_plass_layout_with_direction`.
- Direction flows to PSM `TextRun.direction`; PDF renderer reverses
  glyph order and advances for Rtl runs.
- Dependencies: `unicode-linebreak` 0.1, `unicode-bidi` 0.3.
- 13 tests in `tests/text_engine.rs`; full suite at 609 tests.

### Added — 2026-12-20 (arrolio CLI, library facade, JSON artifacts)

- `arrolio` binary (`src/bin/arrolio.rs`, std-only arg parsing):
  `render` (PDF, `--strict`, `--conformance`, `--metadata`), `layout`
  (canonical layout.json, `--diagnostics`, `--pps`), `diagnostics`,
  `content`, `cham`, `css`, `fo`, `fmt` (PSM/PPS/LayoutSpec model
  languages), `validate` (envelope + typed deserialization), `--help`,
  `--version`; canonical sorted JSON output; exit codes 0/1/2;
  diagnostics summaries on stderr.
- `arrolio::facade`: `layout_flavor` returns `PipelineOutput` (psm,
  pps, context, metadata, stable, diagnostics) with artifact JSON
  helpers; `render_pdf`, `render_pdf_with_conformance`,
  `render_pdf_report`, `content_from_xml`, `content_from_cham`,
  `validate_json`, `format_model_language`, `detect_dialect`.
- `ConfigDrivenPipeline::layout_with_resolution_and_metadata`,
  `render_with_options` returning `RenderReport`.
- 14 CLI integration tests + doctest; full suite at 596 tests; README
  CLI/facade section.

### Added — 2026-12-20 (CSS Paged Media evaluator coverage)

- `arrolio::css`: selectors (type/class/id/compound/descendant/child/
  list/`*`) with specificity, source order, `!important` and
  inheritance; content-role rules emitted into LayoutSpec.
- Page masters: named pages, page pseudos (`:first`/`:left`/`:right`/
  `:nth`), margin boxes → regions with alignment, `@footnote`,
  `bleed`/`marks`, root columns.
- Generated content: `string-set`/`string()` running content,
  counters (`counter`, `counter-reset`/`increment`),
  `target-counter`, bookmarks, `float: footnote`/page floats,
  `leader()` expressions.
- Text/breaking/logical properties → `Style` fields/typed extras;
  `writing-mode`/`text-orientation`/`text-combine-upright` carried.
- `@media print`/`@supports` evaluated, `@font-face` collected;
  unsupported constructs still emit typed ARO-CSS-001/002/003
  diagnostics.
- 8 new tests (CSS tests 2 → 10); full suite at 581 tests.

### Added — 2026-12-20 (runtime content model → v0 Content schema bridge)

- `arrolio::content_bridge::to_content(&content_model::Document) ->
  Result<content::Content>` (also `content_model::to_content` and
  `Document::to_content`): metadata, preface/sections/bibliography,
  deterministic schema-valid ids, inline mapping (styles → spans, href →
  links, sub/sup spans, footnote markers → NoteRef), tables
  (header rows, colspan/rowspan), lists, notes/examples, definitions,
  figures, preformatted text blocks, annotations (CHAM target parsing,
  layers) and constructs for page breaks/index entries/form fields/
  bibliography items.
- Typed errors for malformed ids/targets/payloads; 13 tests in
  `tests/content_bridge.rs` including schema validation and
  GenericAdapter → content → HTML end-to-end; full suite at 573 tests.

### Added — 2026-12-20 (PDF/A-4, PDF/UA-2 and WTPDF conformance profiles)

- `render_pdf::PdfConformance` (`None`, `PdfA4`, `PdfA4f`, `PdfA4e`,
  `PdfUa2`, `WtpdfReuse`, `WtpdfAccessibility`) on `RenderOptions`;
  `DocumentMetadata.lang`.
- PDF/A-4 profiles: XMP `pdfaid:part=4`, `pdfaid:rev=2020`,
  `pdfaid:conformance=F|E`, catalog `/OutputIntents` with a standard
  sRGB OutputIntent and embedded ICC profile (`data/srgb.icc`).
- PDF/UA-2: XMP `pdfuaid:part=2`, catalog `/Lang`,
  `/ViewerPreferences /DisplayDocTitle true`, `/MarkInfo /Marked true`,
  structure `/Namespaces` (`http://iso.org/pdf2/ssn`), Document root
  `/NS` and FENote/H1 role mappings.
- WTPDF 1.0 declarations (`pdfd:conformsTo` reuse1.0 /
  accessibility1.0) and PDF 2.0 structure namespace.
- Non-embedded standard-14 fonts under a conformance profile emit a
  typed `ARO-RENDERER-002` diagnostic in the render report.
- 7 tests in `tests/pdf_conformance.rs`; full suite at 560 tests.

### Added — 2026-12-20 (CHAM JSON → Content adapter)

- `arrolio::cham_adapter` (`convert`, `convert_with_registry`,
  `from_str`, `from_slice`): projects a cham-js parsed document or
  project bundle into `content::Content` — metadata/contributors,
  hierarchy + nested text sections, blocks (stanzas/verse lines,
  text blocks), multi-part pieces, all eight CHAM target syntaxes to
  `Target` variants with marker-table resolution (`ARO-CONTENT-001/003`
  diagnostics), open annotation kinds with `display_order`, params/
  headword/value/skqs-variant image payload, annotation layers from
  section metadata (contributor/role/dynasty/era/era_year/iso/nature)
  and resources registry preservation.
- Offsets documented as zero-based character offsets into marker-stripped
  merged block text; outputs validate against
  `schemas/content.schema.json`.
- 9 tests in `tests/cham_adapter.rs`; full suite at 553 tests.

### Added — 2026-12-20 (HTML/EPUB output: reflowable Content+CSS projection, fixed-layout, EPUB 3 packaging)

- `render_html`: reflowable HTML5 projection from `content::Content`
  (+ optional CSS, TOC nav) covering all 14 block kinds and all inline
  kinds with escaping — no PSM geometry; fixed-layout document helpers
  (`fixed_layout_pages_from_psm`, `render_fixed_layout_html*`) building
  full HTML from PSM/PPS pages while keeping the existing per-page
  fragment API.
- `arrolio::epub`: EPUB 3 packaging — minimal deterministic ZIP writer
  (stored entries, CRC-32, fixed timestamps), `mimetype` first/stored,
  `META-INF/container.xml`, OPF metadata + manifest/spine +
  accessibility metadata, nav document; reflowable
  (`render_epub*`) and fixed-layout (`render_fixed_layout_epub*`,
  `rendition:layout pre-paginated`, per-page viewport from PSM).
- Module docs state the reflowable-vs-fixed-layout boundary;
  10 tests in `tests/html_epub.rs` (544 total).
- `typos.toml`: allow `opf`/`OPF`.

### Added — 2026-12-20 (native LayoutSpec DSL — loom dialect)

- `arrolio::language::layoutspec` (`parse_layoutspec` / `print_layoutspec`):
  lossless textual LayoutSpec dialect parsed through the PARG model
  grammar artifact (`layoutspec "<version>" { ... }`), covering page
  masters, styles, rules with selectors, streams, lanes, generated,
  layers, hierarchy and publication; canonical printing (deterministic
  `parse(print(spec)) == spec`).
- Typed language diagnostics for dialect mismatch, malformed syntax,
  invalid selectors, unknown constructors and closed-shape fields;
  open shapes round-trip extras.
- `docs/language.md` LayoutSpec (loom) section with syntax and a full
  example; 9 tests in `tests/layoutspec_language.rs` (minimal,
  magazine, Han layouts, error matrix, schema validation); full suite
  at 534 tests.

### Added — 2026-12-20 (justification through layout → PSM → PPS → PDF)

- `textlayout::Line` gains `ends_paragraph` (final and forced-break
  lines); greedy forced-break handling fixed so text after a forced
  newline lays out instead of being skipped.
- `engine::to_psm_block` stretches justified non-final lines: the extra
  space per gap is added to ASCII space advances (negative shrink
  preserved), subsequent runs' offsets shift by preceding stretch, and
  `Line.size.width` becomes `max_width`; last/forced-break lines stay
  unstretched.
- 6 new tests in `tests/styling.rs` (greedy + Knuth-Plass justification,
  multi-run lines, PPS baselines, PDF `Tm` spread); full suite at 525.

### Added — 2026-12-20 (Rust layout.json golden suite + schema parity)

- `crates/arrolio/tests/layout_golden.rs`: Rust port of the Ruby
  layout.json golden suite — deterministic scenario (heading, inline
  runs, footnote, second text page, manual page with rect/line/image),
  engine → PSM → canonical JSON golden (`tests/fixtures/golden/
  layout.json`) and first lowered PPS page (`page-1.pps.json`);
  `ARROLIO_UPDATE_GOLDEN=1` regeneration; schema validation against
  `psm.schema.json`/`pps.schema.json`; canonical byte-equality;
  determinism.
- Shared `tests/common/schema.rs` JSON-Schema helper and a
  schema-envelope parity test (schema ids, versions, `$id`, `$schema`).
- PSM `Line` gains the schema-required `"type": "line"` tag
  (`LineKind`); golden fixture line endings pinned with `.gitattributes`.
- 6 new tests; full suite at 519 tests.

### Added — 2026-12-20 (PSM streams/fragments: annotation & float streams, break kinds, continuation)

- Engine emits `stream-annotation` (`Flow::Annotation`) whenever
  placed annotations exist — one fragment per annotation mapped to the
  page region holding its anchor box; `PositionedBlock` placements now
  emit `stream-float` fragments.
- `Fragment.break_kind` semantics cleaned up: `Page` when the next
  fragment lands on a new page, `Region` when a new region,
  `None` for the last fragment or same-region continuation; applied to
  every stream via `assign_break_kinds`.
- Explicit continuation: `Fragment.continuation: Option<bool>` (skipped
  when unset), set for pages opened to hold a split tail; propagated to
  the PSM language print/parse and `schemas/psm.schema.json`.
- 7 new tests; full suite at 513 tests.

### Added — 2026-12-20 (open registries: lanes, box roles, layout handlers)

- `arrolio::registry`: `LaneRegistry` with the nine built-in lanes
  (over, under, inline_after, margin, marks, interlinear, marker,
  side-line, annotation), specs and annotation-kind → lane resolution;
  `AnnotationKindRegistry::suggested_lane` and `register`.
- `BoxRoleRegistry` owning the PSM role → PDF structure type table
  (previously hard-coded in the PDF renderer) with `register`,
  `structure_type` and `"P"` fallback; `render_pdf/document.rs`
  delegates to it.
- `HandlerRegistry<H>`, `LayoutHandler` and `LayoutHandlerRegistry`
  (PSM box kinds → handler descriptors) with runtime registration for
  open/closed extension.
- 14 tests (`tests/registries.rs` + unit tests); full suite at 506.

### Added — 2026-12-20 (CharacterGrid propagation and RunDecoration kinds through PSM/PPS/PDF)

- `common::CharacterGrid` helpers (`line_width`, `page_height`,
  `is_valid`); `PageMaster.character_grid` now propagates to
  `Page.character_grid` and every `TextBlock.character_grid` (body,
  tables, footnotes, furniture, rotated text), and the grid's
  `line_pitch` is applied as the effective line height
  (`TextStyle.line_pitch`, `Flowable::apply_character_grid` across
  composite/list/note/table/TOC flowables).
- `style::Definition` gains `overline`, `emphasis_dot`, `wavy`,
  `side_line`; carried through `TextStyle` and `ParagraphRun`.
  Engine emits all five `RunDecoration` kinds (underline, overline,
  side-line, emphasis-dot, wavy) with sides; PPS `GlyphRun` gains
  `decorations` (schema + PPS language print/parse updated).
- `render_pdf` draws underline, overline, side-line, emphasis dots
  and wavy rules; rotated/vertical runs skipped safely.
- 6 new tests (492 total): grid propagation/pitch, decoration
  definition parsing, all-kinds PSM→PPS→PDF, single-kind mapping, PPS
  schema validation.

### Added — 2026-12-20 (multi-pass resolver: fixed-point ToC/targets, string-set, counters)

- `arrolio::resolver`: `resolve_layout` fixed-point loop over
  `ResolutionState` (headings/ToC, citations, `target_pages`, page
  count, per-page string-set values) with `DEFAULT_MAX_PASSES = 8`,
  `ConvergenceRecord` and `ResolutionOutcome`; non-convergence appends
  a typed `ARO-ENGINE-004` diagnostic with pass/page-count context.
- `FlowContext.target_pages` (`record_target`), `PageFurniture.strings`
  and `.counters`; engine resolves `string(name)` and `counter(name)`
  in header/footer templates and records target page numbers from
  content anchors, heading ids and generated targets.
- `ConfigDrivenPipeline` runs layout through `resolve_layout`: ToC
  lines (with previous-pass page numbers) are placed at the start of
  the first `preface` sequence so ToC size participates in pagination;
  new `max_passes` / `with_max_passes`.
- `layout_spec::LayoutSpec` parses an optional `generated` section
  (`counters`, `string_set`, `targets`) and hands it to the engine;
  string-set selector matching covers heading selectors and page
  pseudos.
- 7 tests in `tests/resolver.rs`; full suite at 486 tests.

### Added — 2026-12-20 (typed diagnostics, loss ledger, diagnostics.json, schema envelope validation)

- Engine diagnostics: `ARO-ENGINE-001` (content overflow),
  `ARO-ENGINE-002` (unfragmentable content larger than region) and
  `ARO-ENGINE-003` (keep constraint relaxed) emitted into
  `LayoutDocument::diagnostics`; keep-with-next chains taller than a
  page no longer open a blank page; happy-path flows emit nothing.
- PSM validation (`LayoutDocument::validate_psm`): `ARO-PSM-001`
  (non-finite geometry) and `ARO-PSM-002` (anchor/structure reference
  to a missing box), plus `ARO-PSM-003` when table emission drops an
  unsupported placed box.
- Renderer diagnostics: `RenderReport { bytes, diagnostics }` with
  `render_pdf_with_report`, `render_pdf_with_options_and_report`,
  `render_document_with_report`,
  `render_document_with_options_and_report`; emits
  `ARO-RENDERER-001`/`002` (glyph/font embedding) plus new
  `ARO-RENDERER-003`–`006` (skipped image, glyph-id-only run,
  ignored offsets, skipped annotation). `lower_psm_with_diagnostics`
  emits `ARO-PPS-001` for PSM constructs with no PPS lowering.
- `diagnostics.json` artifact: `DiagnosticsDocument::from_diagnostics`,
  `LayoutDocument::diagnostics_document`, canonical JSON writers,
  schema-validated.
- Schema envelope validation: `envelope::validate` /
  `validate_model` (same-major SemVer accepted; unknown schema,
  malformed version, major mismatch rejected with typed errors) and
  `validate_envelope()` on Content, LayoutSpec, LayoutDocument,
  PagePresentation, DiagnosticsDocument.
- Diagnostic code registry extended with `ARO-RENDERER-003`–`006`
  (both `data/` and `schemas/` copies).
- 14 tests in `tests/diagnostics.rs`; full suite at 479 tests.

### Added — 2026-12-20 (inline styling parity: underline, colour, baseline shift, links, spacing)

- `TextStyle` and `ParagraphRun` gain `underline` and `fill_color`;
  `Style::Definition` mapping carries them through the generic flow
  builder, tables, FO and headings/TOC/list/note/footnote runs.
- PSM emission now sets per-run and block `style` (font, size, align,
  colour, decoration) and `RunDecoration` underline entries, mirroring
  Ruby `Psm::Emitter`.
- Baseline shift (sub `+0.2em`, sup `−0.4em` in canonical y-down) is
  carried in `TextRun.offsets` and folded into `GlyphRun.baseline`
  during PPS lowering; per-glyph advances include character/word
  spacing.
- PDF renderer draws underline rules (`max(size*0.05, 0.5)` thick,
  `size*0.18` below baseline) and resolves run colours; `href` runs
  emit `BeginAnnotation` link ops (rect + URI) through PPS lowering.
- 5 tests in `tests/styling.rs`; full suite at 465 tests.

### Added — 2026-12-20 (Frame, SignatureConfig, harness modules, renderer-helper parity)

- `arrolio::frame`: `Frame` cursor helper (`remaining_height`,
  `is_full` at ≤ 0.5, `consume`, `cursor_y`, `clone_empty`).
- `arrolio::signature_config`: `SignatureConfig` and `CertLevel`
  (certification level codes, `valid`, Ruby-matching equality).
- `arrolio::harness`: `text_diff` (token Jaccard similarity, paragraph
  matching), `text_extractor` (`pdftotext` pages with safe fallback),
  `pdf_diff` (per-page text similarity/missing/extra), `pixel_diff`
  (`pdftoppm` rasterization, PNG dimension/pixel comparison).
- Renderer-helper parity: unknown structure tags now fall back to `P`
  (Ruby `STRUCT_TYPES.fetch(type, :P)`); tests for every structure
  role, link annotations, XMP namespaces/escaping, and outline nesting.
- Ported strict-mode spec cases to `tests/config_driven_pipeline.rs`.
- 33 new tests (`frame` 5, `signature_config` 4, `harness` 21,
  renderer parity 3); full suite at 460 tests.

### Added — 2026-12-20 (PDF font embedding and raster image embedding)

- `render_pdf::RenderOptions` with `render_pdf_with_options` and
  `render_document_with_options` (existing entry points delegate with
  default options): pre-scans glyph runs for codepoints per font name
  and embeds fonts from `font_paths` as Type0 / Identity-H with
  CIDFontType2, FontDescriptor, FontFile2 (subset) and ToUnicode CMap
  objects; text is emitted as hex GID strings. Missing or unparsable
  fonts fall back to the standard-14 path.
- `DrawBody::Image` rendering: PNG decoded and embedded as FlateDecode
  image XObject, JPEG passed through as DCTDecode, SVG rasterized via
  `rsvg-convert` when available; document-wide image registry and
  per-page `/Resources /XObject`; missing files are skipped.
- `ConfigDrivenPipeline`: registers `layout_spec.font_paths` with
  `fontmetrics::Registry`, resolves referenced font names via
  `FontScanner`, and passes the resolved paths to the renderer.
- Workspace dependencies `png` 0.18 and `flate2` 1.
- Shared synthetic TTF test helper in `tests/common/`; 4 tests in
  `tests/pdf_embedding.rs`; full suite at 423 tests.

### Added — 2026-12-20 (font subsystem: TrueType metrics, scanner, embedder, text encoder)

- `arrolio::fontmetrics`: `TrueTypeMetrics` (cmap/hmtx/head/hhea/OS-2
  via `ttf-parser`), process-global `Registry` (`register_ttf`,
  `register_ttf_all` strict, lookup, reset), and `GlyphMeasurer`
  resolving TTF → standard-14 AFM → estimate with per-run font
  overrides.
- `arrolio::font_scanner`: `FontScanner` indexing TTF families/styles
  from name tables with the Ruby default directories and first-wins
  ordering.
- `arrolio::font_embed`: `Embedder` (sparse TrueType subsetting that
  keeps glyph ids, composites included; widths in 1000-unit space;
  ToUnicode CMap in Ruby's exact format; ASCII-preferring inverse
  map), `EmbeddedFont`, `SubsetFont`, `TextEncoder` (Identity-H
  2-byte GIDs), and `ModelError::Render`.
- Workspace dependency `ttf-parser` 0.25.
- 9 tests in `tests/font_subsystem.rs` using a programmatic synthetic
  TTF (composites, shared space/NBSP gid, non-1000 UPEM).

### Added — 2026-12-20 (GenericFlowBuilder and ConfigDrivenPipeline)

- `arrolio::generic_flow_builder`: port of Ruby
  `Arrolio::GenericFlowBuilder` — page sequences, cover conditions and
  `{{key}}` interpolation, section/heading building with inline-header
  numbering, paragraph/note/example/term/figure/image/list/
  bibliography/table/preformatted/page-break dispatch, footnote markers,
  endnotes, asset resolution, table geometry/caption styles and
  keep-with-next chains.
- `arrolio::config_driven_pipeline`: port of Ruby
  `Arrolio::ConfigDrivenPipeline` — flavor directory loading (manifest,
  layout_spec, adapter_rules, flow_rules), adapter → generic flow
  builder → engine layout, `populate_toc`, `layout_psm` and `render`
  (PSM → PPS → PDF via `render_document`).
- `flowables::TextStyle: From<&style::Definition>`,
  `textlayout::ParagraphRun` gains `baseline_shift` and `href`,
  `Alignment::from_name`, `ImageFlowable::with_style`.
- 38 tests (`tests/generic_flow_builder.rs` 32,
  `tests/config_driven_pipeline.rs` 6); full suite at 410 tests.

### Added — 2026-12-20 (flavor manifest/registry and generic XML adapter)

- `arrolio::flavor`: `Manifest` (manifest.yml load + required-field and
  config-file validation, `config_path_for`), `Registry<T>` (register,
  lookup, names, reset) and `ModelError::Flavor` mirroring Ruby
  `Arrolio::FlavorError`.
- `arrolio::generic_adapter`: config-driven XML adapter mirroring Ruby
  `Arrolio::GenericAdapter` — rules via YAML (`yeptris`), XML via
  `leptris` SAX with a parent-linked element arena, selector paths and
  attribute predicates, metadata/section/preface/cover/bibliography/
  footnote/title-block extraction, all element converters, embedded
  blocks, inline-run collection (inline styles, span classes, sub/sup
  baselines, `fn` markers, stem/MathML via `math_ml`, tabs/breaks, text
  normalization), inline SVG viewBox scaling.
- 69 tests (`tests/flavor.rs` 14, `tests/generic_adapter.rs` 55) plus
  synthetic sample/altvocab flavor fixtures.

### Added — 2026-12-19 (Ruby-parity runtime Content model)

- `arrolio::content_model`: runtime Content model mirroring Ruby
  `Arrolio::Content::*` — `Document` (metadata, sections, preface,
  bibliography, cover, footnotes, title_block, annotations), `Section`,
  `Paragraph`, `InlineRun` (+ `BaselineShift`), `Heading`, `Hyperlink`,
  `Formula`, `Preformatted`, `PageBreak`, `Footnote`, `IndexEntry`,
  `FormField`, `Table`/`TableRow`/`TableCell`, `List`/`ListItem`,
  `Image`, `Note`, `Example`, `TermEntry`, `FigureGroup`,
  `BibliographyItem`, `Annotation`/`AnnotationTarget`, `Node`, and the
  `Builder`/`SectionBuilder`/`ParagraphBuilder` fluent builders.
- Distinct from the v0 schema `content` module; style ids are strings
  (`"body"`, `"heading_1"`, ...) with exact Ruby defaults.
- 78 tests in `crates/arrolio/tests/content_model.rs`.

### Added — 2026-12-19 (style registry, layout-spec loader, asset resolver, embedded blocks, CHAM annotation entries)

- `arrolio::style`: `StyleValue`, `Definition`, `Registry` and
  `Loader` mirroring Ruby `Arrolio::Style` (defaults, truthy/numeric
  coercion, parent-chain resolution with cycle protection).
- `arrolio::layout_spec`: Ruby-compatible `LayoutSpec` + `Loader`
  (YAML via `yeptris`), `PageTemplate`/`Region`/`RegionExtents`,
  `PageTemplateSelector`, `ScaleLength`, `LaneSpec`, `Layer`, `Flow`,
  `parse_length` and `resolve_style`.
- `arrolio::asset_resolver`: `AssetResolver` (`resolve`,
  `from_input_path`, relative/absolute/http handling).
- `arrolio::embedded_block_extractor`: leptris-based element tree
  extraction of embedded note/example blocks, skipping section
  ancestors.
- `arrolio::cham::parse_annotations`: CHAM annotation-entry parser
  with typed `ARO-CONTENT-001`/`002` diagnostics; `Target::Marker`
  added to the Content schema for unresolved `{N}` entries.
- Workspace dependency `yeptris` 0.6.113 (`vendored`).
- 48 tests across `tests/style.rs`, `tests/layoutspec_loader.rs`,
  `tests/asset_resolver.rs`, `tests/embedded_block_extractor.rs`,
  `tests/cham_entries.rs`.

### Added — 2026-12-19 (font manifest, resolver, and shared helper modules)

- `arrolio::font`: `Manifest` (per-family variant map + fallback chain,
  JSON construction, `to_flat_paths` over existing files, `resolve`,
  `path_for`, `required_families`), `STANDARD_14`, and `Resolver`
  (manifest → font paths → standard-14 chain, lenient/strict modes,
  `resolved`/`unresolved` records, strict mode returns
  `ModelError::Validation` listing unresolved fonts).
- `arrolio::color`: `Color` parsing `#RGB`, `#RRGGBB`, `rgb(...)`
  integer/percentage, named colors; `grayscale`, `to_grayscale_float`.
- `arrolio::column_set`: `ColumnSet` geometry helper.
- `arrolio::text_direction`: `DetectedDirection` (`Ltr`/`Rtl`/`Mixed`),
  `detect`, `rtl`, `ltr`, `neutral`, `reverse_for_rtl`.
- `arrolio::common::WritingMode`: `vertical`, `rtl`, `ltr`,
  `inline_direction`, `block_direction`, `parse`.
- `crates/arrolio/tests/font.rs` (4 tests) and
  `crates/arrolio/tests/helpers.rs` (4 tests).

### Added — 2026-12-19 (page sequences, running headers/footers, page furniture)

- `arrolio::flowables::PageSequenceStart` (role, header/footer
  templates, header/footer alignment, initial page number, title
  template) and `Flowable::PageSequence`; zero height, unsplittable.
- `arrolio::engine`: active page-sequence state (role, running
  header/footer templates, alignments, title template) carried onto
  every opened page; a sequence opens a new page only when the current
  page has content. Finalize substitutes `%d` with the page number and
  resolves header alignment (explicit, otherwise even left / odd right).
- PSM emission: `before`/`after` regions carry header/footer
  `TextBlock`s (page-master region extents, falling back to the page
  margins), plus `running:header` / `running:footer` streams with
  page fragments.
- `arrolio::flow_context`: `PageFurniture` (number, role,
  header/footer text and alignments, title text) on
  `FlowContext::pages`.
- `crates/arrolio/tests/engine_furniture.rs`: 8 tests covering page
  sequence switching, `%d` substitution, parity/override alignment,
  PSM regions and streams, margin fallback, and page furniture.

### Added — 2026-12-19 (multi-page tagged PDF document rendering)

- `arrolio::render_pdf::render_document(pages, metadata, headings)` with
  `PdfPage` and `DocumentMetadata`: renders one multi-page PDF with a
  `/Pages` tree, per-page content streams and link annotations, and a
  shared font dictionary; `render_pdf` keeps its signature and delegates.
- Tagged structure tree built from `BeginMarkedContent` ops:
  `/StructTreeRoot` with one `/StructElem` per occurrence (`S` mapped
  from PSM roles to standard PDF types, `Pg`, `K`, `P`), `/ParentTree`
  number tree (`Nums` arrays indexed by MCID), page `/StructParents`
  and catalog `/MarkInfo /Marked true`.
- `/Outlines` from `HeadingEntry` records, nested by heading level
  (Title, Parent, Prev/Next, Dest `[page /XYZ 0 height null]`, Count),
  attached to the catalog.
- Document metadata: trailer `/Info` dictionary (Title, Author,
  Creator, Producer, optional dates) and catalog XMP `/Metadata` stream
  (`dc:title`, `dc:creator`, `pdf:Producer`, `xmp:CreatorTool`,
  optional dates) with deterministic `arrolio` defaults and no
  timestamps unless provided.
- `crates/arrolio/tests/pdf_document.rs`: 8 tests covering the page
  tree, content streams, structure/ParentTree, nested outlines,
  metadata/XMP determinism, UTF-16 text strings and validation.

### Added — 2026-12-19 (keep rules, FlowContext, cross-reference registry, ToC)

- `arrolio::flowables::TextStyle` gains `keep_together`,
  `keep_with_next`, `page_break_before`, `page_break_after` and
  `margin_left`; `Flowable` gains `keep_together`, `keep_with_next`,
  `page_break_before`, `page_break_after` and `min_keep_height`
  (text/heading first-line, list first item, table caption+header+
  first welded group, whole flowable otherwise).
- `arrolio::engine`: `page_break_before` opens a new page, keep-with-next
  chains move to a fresh page when they do not fit, heading placements
  are recorded, and `layout_flowables_with_context` fills a caller's
  `FlowContext`. `layout_flowables` keeps its signature and delegates.
- `arrolio::flow_context`: `FlowContext` (page number/count, citation
  registry, heading entries, `total_pages`) and `HeadingEntry`.
- `arrolio::cross_reference`: `CrossReferenceRegistry` with `Entry`,
  `record`, `page_number_for`, `entry_for`, `toc_entries(max_level)`,
  `is_empty` and `len`.
- `arrolio::flowables`: `TocLineFlowable` (title, dot leader,
  right-aligned page number, `margin_left` indent) and
  `Flowable::TocLine`, emitted through the engine's text-block path.
- `arrolio::toc_builder`: `style_id_for` and `build_flowables` building
  `TocLineFlowable`s from heading entries (`sub`/`toc_entry_sub` for
  level >= 2, `entry`/`toc_entry` otherwise).

### Added — 2026-12-19 (MathML inline-run extractor)

- `arrolio::math_ml`: MathML presentation walker mirroring Ruby
  `Arrolio::MathML::InlineRunExtractor`. `BaselineShift`
  (`Normal`/`Sub`/`Sup`), `InlineRun` (`text`, `style_id`, `href`,
  `baseline_shift`, `font_size_scale`), and `InlineRunExtractor`
  (`base_style`, `"math"` default) parsing through the `leptris` DOM;
  `<mi>` emits `math_identifier` runs, token elements keep the parent
  style, `<msub>`/`<msup>`/`<msubsup>`/`<munder>`/`<mover>`/
  `<munderover>` emit shifted `0.7`-scaled scripts, `<mfrac>` emits
  numerator + `/` + denominator, and parse failures return no runs.

### Added — 2026-12-19 (table layout subsystem)

- `arrolio::table`: `Grid` (colspan/rowspan occupancy, `Placement`,
  `placements_starting_in`, `atomic_row_groups`), `SplitPolicy`
  (ordered greedy packing with `whole_move`), `AutoLayout` (content-
  based column widths), the runtime `Table`/`TableRow`/`TableCell`/
  `TableFootnote` model, and `TableFlowable` (caption, repeated header,
  cell borders, valign, rowspan deficits, footnotes, split with
  `(continued)` caption and whole-table move).
- `arrolio::flowables`: `Flowable::Table(TableFlowable)` (re-exported)
  and `PlacedBox::Rect`/`PlacedRect`; `arrolio::engine` emits table cell
  text as `TextBlock` boxes and cell borders as `M/L/L/L/Z` `Path`
  boxes with stroke styles, and handles whole-move splits on a fresh
  page.

### Added — 2026-12-19 (composite flowables and rotated/positioned layout)

- `arrolio::flowables` gains `ListFlowable`/`ListItem`/`ListMarker`/`ListKind`,
  `NoteFlowable` (hanging and block label modes), `GroupFlowable`,
  `FigureFlowable`, `RotatedText`, `PositionedBlock` and `TwoColumnBlock`,
  with the matching `Flowable` enum variants and `Flowable::emit`.
- `arrolio::engine::layout_flowables` renders composite children through the
  shared PSM path (markers, body blocks, images, anchors), keeps figures
  together on the next page, splits lists/groups at item/child boundaries,
  emits rotated-text PSM blocks (`Orientation::Rotated` with `rotation`
  style), positioned-block children at fixed coordinates, and two-column
  columns side by side.

### Added — 2026-12-19 (mixed-flowable paged engine)

- `arrolio::flowables` gains `Spacer`, `PageBreak`, `HeadingFlowable`,
  `ImageFlowable` and `FootnoteMarkerFlowable` (with `Footnote`,
  `FootnoteBlock`/`FootnotePage`, and the shared `laid_out` footnote
  policy — `body_flowable`, `footnote_style`, `margin_bottom`,
  `ZONE_GAP`, `MM_TO_PT`), plus the `Flowable` enum.
- `arrolio::engine::layout_flowables` lays out a mixed flowable list into
  the PSM: page breaks, splittable spacers, unsplittable image boxes with
  `Figure` structure nodes, heading anchors, and per-page footnote
  bookkeeping (footnote region, `PlacedAnnotation` of kind `footnote`,
  annotation anchors, `Note` structure nodes and `stream-footnote`
  fragments). `layout_text` keeps its signature and delegates to it.

### Changed — 2026-12-19 (PSM/PPS languages parse through PARG)

- The shared PSM/PPS model language is defined by the PARG grammar
  `crates/arrolio/grammars/arrolio-model.parg` and parsed through its
  sealed artifact `crates/arrolio/grammars/artifacts/arrolio-model.json` via `parsanol::PargArtifact`
  (replacing the hand-written lexer/recursive-descent parser). PARG
  parse failures surface as typed `ModelError::Language` with
  line/column; the canonical printer and model layers are unchanged and
  `parse(print(model)) == model` still holds.

### Added — 2026-12-19 (PPS to PDF renderer)

- `arrolio::render_pdf::render_pdf`: one-page PDF 2.0 from a
  `PagePresentation` built on `claricle-pdf`'s COS model and serializer —
  shapes (rect, ellipse, polygon, line) with fill/stroke styles, paths
  (`M`/`L`/`C`/`Q`/`Z`), glyph text runs mapped to standard-14 Type1 base
  fonts (Times/Helvetica/Courier, unknown → Helvetica) with baseline `Tm`
  and per-glyph advances, `BDC`/`EMC` marked content, and link annotations;
  image draws are skipped without failing.

### Added — 2026-12-19 (XML parsing through leptris)

- The XSL-FO front end parses XML through the `leptris` crate
  (libleptris' SAX face, edition-2 names with namespace prefixes and
  interleaved character data) instead of a private parser; the
  `leptris` runtime dependency links libleptris at build time.

### Added — 2026-12-19 (Knuth-Plass paragraph breaker)

- `arrolio::textlayout::knuth_plass::knuth_plass_layout`: optimal
  Knuth-Plass line breaking ported from Ruby (`Box`/`Glue`/`Penalty`
  items, parfill glue, hyphen penalties, demerits, active-node dynamic
  program, emergency-stretch pass, forced breaks) returning the
  `greedy_layout` `Line` shape; `TextStyle` gains
  `line_break: LineBreak` (`Greedy` default, `KnuthPlass`) and
  `TextFlowable::laid_out` dispatches on it.

### Added — 2026-12-19 (PPS to HTML renderer)

- `arrolio::render_html::render_html`: fixed-layout HTML page fragment
  from a `PagePresentation` — absolutely positioned shapes, images,
  inline SVG paths, glyph text spans (font lookup, size, baseline),
  marked-content wrappers and annotation links, with HTML escaping.

### Added — 2026-12-19 (PPS to SVG renderer)

- `arrolio::render_svg::render_svg`: emits an SVG document from a
  `PagePresentation` in canonical top-left points — shapes (rect,
  ellipse, polygon, line), paths (`M/L/C/Q/Z`), images (resource refs),
  glyph text runs (font name lookup, size, baseline), marked-content
  groups and annotation links, with XML escaping.

### Added — 2026-12-19 (XSL-FO 1.1 front end)

- `arrolio::fo::compile`: XSL-FO 1.1 first slice (XML parsed through
  libleptris) —
  `fo:simple-page-master` (page size, margins, region-body margins,
  region extents) to `PageMaster`s; `fo:block`/`fo:inline` text to
  `TextFlowable`s with font, size, alignment and spacing; unsupported
  elements/properties/vendor extensions emit typed ARO-FO-001/002/003
  diagnostics.

### Added — 2026-12-19 (CSS Paged Media front end)

- `arrolio::css::compile`: `@page` rules (size, margins, named page
  selectors) compile to `PageMaster`s and simple style rules
  (font-family, font-size, color, text-align) compile to `Style`s;
  unsupported at-rules/selectors/properties emit typed ARO-CSS-001/002/003
  diagnostics.

### Added — 2026-12-19 (CHAM inline markers)

- `arrolio::cham::parse_inline_markers`: strips `{N}`/`{/N}` markers,
  returns half-open character-offset ranges on clean text (overlapping
  and enclosed ranges), and emits typed ARO-CONTENT-001/002 diagnostics
  for unmatched, unclosed and duplicate markers.

### Added — 2026-12-19 (paged engine and PSM emission)

- `arrolio::engine::layout_text`: paginates `TextFlowable`s on a page
  master's body region (fit checks, margin-overlap collapse, head/tail
  splitting across pages) and emits a `LayoutDocument` with canonical
  top-left geometry, glyph advances, structure nodes, anchors from
  anchor ids and body stream fragments.

### Added — 2026-12-19 (text flowable and margin collapse)

- `arrolio::flowables`: `TextFlowable` parity with Ruby — height/emit
  with margins counted inside, math-line factor, `min_keep_height` for
  widows, `do_split` head/tail re-flow with line-boundary separators,
  `margin_overlap` = `min(prev space_after, curr space_before)`.

### Added — 2026-12-19 (greedy text layout)

- `arrolio::textlayout`: paragraph line breaking ported from Ruby
  `Arrolio::TextLayout` — `break_opportunities` (spaces, hyphens, em
  dashes, soft hyphens, zero-width spaces, forced newlines), `greedy_layout`
  first-fit breaker with char-offset slicing, placed-run chunk widths,
  alignment `x_offset` and `justify_stretch`.

### Added — 2026-12-19 (font metrics and glyph measurer)

- `arrolio::fontmetrics`: AFM metrics for the 14 PDF standard Type 1
  fonts (vendored `data/afm`), `AfmMetrics` width/ascender/descender/
  cap-height/line-height lookups, and `GlyphMeasurer` with the Ruby
  facade semantics (width_of_string, width_of_run with character/word
  spacing, 0.5em estimate fallback for unknown fonts).

### Added — 2026-12-19 (layout.json diff harness)

- `arrolio::diff::diff_json`: structural diff of two JSON documents with
  JSON-pointer paths and `Changed`/`Missing`/`Unexpected` kinds,
  mirroring Ruby `Arrolio::Harness::LayoutJsonDiff`; deterministic key
  and array-index order.

### Added — 2026-12-19 (page geometry)

- `arrolio::geometry`: page masters compile to concrete geometry mirroring
  Ruby `Arrolio::LayoutSpec::PageTemplate` — named page sizes (A3..Tabloid),
  absolute length conversion (pt/mm/cm/in/pc), margins (single or edges,
  start/end fallbacks), region extents and computed body/before/after/
  start/end rects; `LayoutSpec::page_geometry(name)` with a typed error for
  unknown masters.

### Added — 2026-12-19 (PSM to PPS lowering)

- `arrolio::pps::lower_psm`: pure lowering of a `LayoutDocument` into
  `PagePresentation` pages — font/image resources (`F1..`/`I1..`),
  marked-content ops tied to structure nodes (`P` text blocks, `Figure`
  images), glyph text runs (text, glyphs, advances, offsets, direction,
  orientation, baseline, size, style), draw ops for images and paths,
  group recursion and mcid assignment. Mirrors the Ruby
  `Arrolio::Pps::Lowering`.
- Tests: fixture lowering, PPS-language round-trip, images/paths/groups.

### Added — 2026-12-19 (PSM and PPS languages)

- `arrolio::language` — textual PSM and PPS languages with a published
  EBNF (see `docs/language.md`): recursive-descent parser, canonical
  deterministic printer, geometry constructors (`rect`, `point`, `size`,
  `grid`, `range`, path commands `M/L/C/Q/Z`), comments, typed
  `ModelError::Language { line, column, message }` diagnostics.
- Lossless round-trip `parse(print(model)) == model` for both models,
  covering every box/run kind and every PPS op; fixtures and
  `tests/language.rs`.

### Added — 2026-12-19 (workspace + models v0)

- Single `arrolio` crate with the model contract: Content, LayoutSpec, PSM,
  PPS, diagnostics, registries, canonical JSON.
- Schema envelope (`schema`, `schema_version` 0.1.0) on every document.
- 20 built-in CHAM annotation kinds and the shared diagnostic code registry
  embedded in the crate.
- LayoutSpec rule selector parser/printer (content role / node type +
  page pseudo-classes).
- Vendored `schemas/` (JSON Schema 2020-12 + fixtures) from
  `arrolio/arrolio`; tests validate all fixtures and round-trip them through
  the Rust types.
- CI workflow modeled on the parsanol Rust pipeline (lint, security, tests
  on six platforms, MSRV, docs, publish check).
