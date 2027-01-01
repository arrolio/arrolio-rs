# AXF compatibility matrix

Registry: `arrolio.axf-compat` 0.1.0 — namespace `http://www.antennahouse.com/names/XSL/Extensions`.

Source of truth: `crates/arrolio/data/axf-extensions.json` (embedded in `arrolio::axf`).
Reference inventory: Antenna House Formatter V7.5 XSL/CSS Extensions reference (ahf-ext.html) plus Metanorma priority inventory.

Statuses:

- **mapped** — mapped onto an active Arrolio model field; the FO front end applies the value (for example `axf:text-orientation` → `style.text_orientation`).
- **preserved** — accepted without loss into typed `axf_*` model extras (`Style.extra` or `LayoutSpec.generated.extra["axf_page_sequence"]`) for downstream consumers.
- **unsupported** — recognized but not representable; the FO front end emits a typed `ARO-FO-003` diagnostic naming the extension, category and rationale. Unknown `axf:*` names also emit `ARO-FO-003` (never silently dropped).

Totals: 186 extensions — mapped 4, preserved 106, unsupported 76.

Categories: `forms` 27, `page_numbering` 15, `pagination` 36, `pdf` 17, `typography` 33, `vertical_cjk` 58.

## Full matrix

| Extension | Kind | Category | Status | Model target | Rationale |
|---|---|---|---|---|---|
| `axf:abbreviation-character-count` | property | pagination | preserved | `style.extra.axf_abbreviation_character_count` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:action-type` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:alttext` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:annotation-createdate` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:annotation-file-name` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:annotation-modifydate` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:annotation-type` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:append-non-end-of-line-characters` | property | vertical_cjk | preserved | `style.extra.axf_append_non_end_of_line_characters` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:append-non-starter-characters` | property | vertical_cjk | preserved | `style.extra.axf_append_non_starter_characters` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:assumed-page-number` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.assumed_page_number` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:auto-letter-spacing` | property | vertical_cjk | preserved | `style.extra.axf_auto_letter_spacing` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:avoid-widow-word` | property | vertical_cjk | preserved | `style.extra.axf_avoid_widow_word` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:avoid-widow-words` | property | vertical_cjk | preserved | `style.extra.axf_avoid_widow_words` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:avoid-widow-words-cjk-punctuation` | property | vertical_cjk | preserved | `style.extra.axf_avoid_widow_words_cjk_punctuation` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:background-image-resolution` | property | pagination | preserved | `style.extra.axf_background_image_resolution` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:base-uri` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:baseline-block-snap` | property | vertical_cjk | preserved | `style.extra.axf_baseline_block_snap` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:baseline-grid` | property | vertical_cjk | preserved | `style.extra.axf_baseline_grid` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:bleed` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:bleed-bottom` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:bleed-left` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:bleed-right` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:bleed-top` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:bookmark-include` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:border-connection-form` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:border-double-thickness` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:border-radius` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:break-distance` | property | pagination | preserved | `style.extra.axf_break_distance` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:column-number-format` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.column_number_format` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:condensed-text-align-last` | property | pagination | preserved | `style.extra.axf_condensed_text_align_last` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:counter-style` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:crop-offset` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:crop-offset-bottom` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:crop-offset-left` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:crop-offset-right` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:crop-offset-top` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:custom-property` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:destination-type` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:document-info` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:document-info-include` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:except-non-end-of-line-characters` | property | vertical_cjk | preserved | `style.extra.axf_except_non_end_of_line_characters` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:except-non-starter-characters` | property | vertical_cjk | preserved | `style.extra.axf_except_non_starter_characters` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:field-checked` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-default-text` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-editable` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-flags` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-format` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-format-category` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-multiline` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-multiple` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-name` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-password` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-readonly` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-required` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-scroll` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-selected` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:field-top-index` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:float-move` | property | pagination | preserved | `style.extra.axf_float_move` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:float-reference` | property | pagination | preserved | `style.extra.axf_float_reference` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:float-wrap` | property | pagination | preserved | `style.extra.axf_float_wrap` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:float-x` | property | pagination | preserved | `style.extra.axf_float_x` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:float-y` | property | pagination | preserved | `style.extra.axf_float_y` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:flush-zone` | property | pagination | preserved | `style.extra.axf_flush_zone` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:font-face` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:font-feature-settings` | property | vertical_cjk | preserved | `style.extra.axf_font_feature_settings` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:footnote-max-height` | property | pagination | preserved | `style.extra.axf_footnote_max_height` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:footnote-number` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:footnote-number-citation` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:footnote-number-initial` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:footnote-number-reset` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:footnote-position` | property | pagination | preserved | `style.extra.axf_footnote_position` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:form` | element | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:form-field` | element | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:form-field-event` | element | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:form-field-option` | element | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:formatter-config` | element | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:hanging-punctuation` | property | vertical_cjk | preserved | `style.extra.axf_hanging_punctuation` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:hyphenation-info` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:hyphenation-minimum-character-count` | property | vertical_cjk | preserved | `style.extra.axf_hyphenation_minimum_character_count` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:image-preproc` | property | pagination | preserved | `style.extra.axf_image_preproc` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:image-resolution` | property | pagination | preserved | `style.extra.axf_image_resolution` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:indent-here` | property | pagination | preserved | `style.extra.axf_indent_here` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:index-page-citation-range-f-suffix` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.index_page_citation_range_f_suffix` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:index-page-citation-range-ff-suffix` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.index_page_citation_range_ff_suffix` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:initial-letters` | property | pagination | preserved | `style.extra.axf_initial_letters` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:initial-letters-first-line-head-height` | property | pagination | preserved | `style.extra.axf_initial_letters_first_line_head_height` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:initial-letters-start-intrusion` | property | pagination | preserved | `style.extra.axf_initial_letters_start_intrusion` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:initial-letters-width` | property | pagination | preserved | `style.extra.axf_initial_letters_width` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:initial-volume-number` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.initial_volume_number` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:inline-overflow-align` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:justify-nbsp` | property | vertical_cjk | preserved | `style.extra.axf_justify_nbsp` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:kansuji-grouping-letter` | property | vertical_cjk | preserved | `style.extra.axf_kansuji_grouping_letter` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:kansuji-letter` | property | vertical_cjk | preserved | `style.extra.axf_kansuji_letter` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:kansuji-style` | property | vertical_cjk | preserved | `style.extra.axf_kansuji_style` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:keep-together-within-dimension` | property | pagination | preserved | `style.extra.axf_keep_together_within_dimension` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:kerning-mode` | property | typography | mapped | `style.font_kerning` | Maps none to kerning off and normal/auto to pair kerning on. |
| `axf:layer-settings` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:leader-expansion` | property | pagination | preserved | `style.extra.axf_leader_expansion` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:letter-spacing-side` | property | vertical_cjk | preserved | `style.extra.axf_letter_spacing_side` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:ligature-mode` | property | vertical_cjk | preserved | `style.extra.axf_ligature_mode` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-break` | property | vertical_cjk | preserved | `style.extra.axf_line_break` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number` | property | vertical_cjk | preserved | `style.extra.axf_line_number` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-initial` | property | vertical_cjk | preserved | `style.extra.axf_line_number_initial` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-interval` | property | vertical_cjk | preserved | `style.extra.axf_line_number_interval` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-position` | property | vertical_cjk | preserved | `style.extra.axf_line_number_position` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-reset` | property | vertical_cjk | preserved | `style.extra.axf_line_number_reset` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-start` | property | vertical_cjk | preserved | `style.extra.axf_line_number_start` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-text-align` | property | vertical_cjk | preserved | `style.extra.axf_line_number_text_align` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:line-number-width` | property | vertical_cjk | preserved | `style.extra.axf_line_number_width` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:media-play-mode` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:merge-sequential-page-numbers` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.merge_sequential_page_numbers` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:multimedia-treatment` | property | forms | unsupported | — | Interactive form/annotation/multimedia feature outside the Arrolio layout model. |
| `axf:normalize` | property | vertical_cjk | preserved | `style.extra.axf_normalize` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:normalize-exclude` | property | vertical_cjk | preserved | `style.extra.axf_normalize_exclude` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:number-transform` | property | vertical_cjk | preserved | `style.extra.axf_number_transform` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:number-type` | property | vertical_cjk | preserved | `style.extra.axf_number_type` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:outline-expand` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:outline-external-destination` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:outline-group` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:outline-internal-destination` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:outline-level` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:outline-title` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:output-volume-break` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.output_volume_break` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:output-volume-filename` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.output_volume_filename` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:output-volume-info` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:overflow` | property | pagination | preserved | `style.extra.axf_overflow` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-condense` | property | pagination | preserved | `style.extra.axf_overflow_condense` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-condense-limit-font-size` | property | pagination | preserved | `style.extra.axf_overflow_condense_limit_font_size` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-condense-limit-font-stretch` | property | pagination | preserved | `style.extra.axf_overflow_condense_limit_font_stretch` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-condense-limit-letter-spacing` | property | pagination | preserved | `style.extra.axf_overflow_condense_limit_letter_spacing` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-condense-limit-line-height` | property | pagination | preserved | `style.extra.axf_overflow_condense_limit_line_height` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-limit` | property | pagination | preserved | `style.extra.axf_overflow_limit` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-limit-block` | property | pagination | preserved | `style.extra.axf_overflow_limit_block` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-limit-inline` | property | pagination | preserved | `style.extra.axf_overflow_limit_inline` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overflow-replace` | property | pagination | preserved | `style.extra.axf_overflow_replace` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:overprint` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:page-labels-format` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.page_labels_format` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:page-labels-prefix` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.page_labels_prefix` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:page-number-prefix` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.page_number_prefix` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:pdftag` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:physical-page-number` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.physical_page_number` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:printer-marks-over-content` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:punctuation-trim` | property | vertical_cjk | preserved | `style.extra.axf_punctuation_trim` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:quotetype` | property | vertical_cjk | preserved | `style.extra.axf_quotetype` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:repeat-cell-content-at-break` | property | pagination | preserved | `style.extra.axf_repeat_cell_content_at_break` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:require` | property | pdf | unsupported | — | PDF output/prepress feature owned by eikogram-pdf; not mapped in the layout model. |
| `axf:reverse-page` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.reverse_page` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:reverse-page-number` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.reverse_page_number` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:ruby` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:ruby-base` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:ruby-text` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:script-font` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:soft-hyphen-treatment` | property | vertical_cjk | preserved | `style.extra.axf_soft_hyphen_treatment` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:space-between-digit-and-punctuation` | property | vertical_cjk | preserved | `style.extra.axf_space_between_digit_and_punctuation` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:space-between-punctuation-and-digit` | property | vertical_cjk | preserved | `style.extra.axf_space_between_punctuation_and_digit` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:space-end-punctuation` | property | vertical_cjk | preserved | `style.extra.axf_space_end_punctuation` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:space-start-punctuation` | property | vertical_cjk | preserved | `style.extra.axf_space_start_punctuation` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:spread-page-master` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:spread-region` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:suppress-duplicate-page-number` | property | page_numbering | preserved | `generated.extra.axf_page_sequence.suppress_duplicate_page_number` | Preserved on the page-sequence AXF data and inherited style extras. |
| `axf:tab` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:tab-align` | property | pagination | preserved | `style.extra.axf_tab_align` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:tab-stops` | property | pagination | preserved | `style.extra.axf_tab_stops` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:tab-treatment` | property | pagination | preserved | `style.extra.axf_tab_treatment` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:table-cell-repeated-marker` | element | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:text-align-first` | property | pagination | preserved | `style.extra.axf_text_align_first` | Preserved as a typed style extra for flow/pagination consumers. |
| `axf:text-autospace` | property | vertical_cjk | mapped | `style.text_autospace` | Maps to Han-Latin automatic spacing (ideograph-alpha/ideograph-numeric). |
| `axf:text-combine-horizontal` | property | vertical_cjk | mapped | `style.text_combine_upright` | Maps to tate-chu-yoko text-combine-upright (all/digits). |
| `axf:text-emphasis-font-family` | property | vertical_cjk | preserved | `style.extra.axf_text_emphasis_font_family` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-emphasis-font-size` | property | vertical_cjk | preserved | `style.extra.axf_text_emphasis_font_size` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-emphasis-offset` | property | vertical_cjk | preserved | `style.extra.axf_text_emphasis_offset` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-emphasis-position` | property | vertical_cjk | preserved | `style.extra.axf_text_emphasis_position` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-emphasis-style` | property | vertical_cjk | preserved | `style.extra.axf_text_emphasis_style` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-justify-trim` | property | vertical_cjk | preserved | `style.extra.axf_text_justify_trim` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-line-color` | property | vertical_cjk | preserved | `style.extra.axf_text_line_color` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-line-style` | property | vertical_cjk | preserved | `style.extra.axf_text_line_style` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-orientation` | property | vertical_cjk | mapped | `style.text_orientation` | Maps to the model text-orientation field (mixed/upright/sideways). |
| `axf:text-overflow` | property | typography | unsupported | — | Recognized AXF extension without an Arrolio model construct; emit a typed ARO-FO-003 diagnostic. |
| `axf:text-replace` | property | vertical_cjk | preserved | `style.extra.axf_text_replace` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-stroke-color` | property | vertical_cjk | preserved | `style.extra.axf_text_stroke_color` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-stroke-width` | property | vertical_cjk | preserved | `style.extra.axf_text_stroke_width` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-treat-as` | property | vertical_cjk | preserved | `style.extra.axf_text_treat_as` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:text-underline-position` | property | vertical_cjk | preserved | `style.extra.axf_text_underline_position` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:vertical-underline-side` | property | vertical_cjk | preserved | `style.extra.axf_vertical_underline_side` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:word-break` | property | vertical_cjk | preserved | `style.extra.axf_word_break` | Preserved as a typed style extra for the vertical/CJK composition layer. |
| `axf:word-wrap` | property | vertical_cjk | preserved | `style.extra.axf_word_wrap` | Preserved as a typed style extra for the vertical/CJK composition layer. |
