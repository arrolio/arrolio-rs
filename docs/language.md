# Arrolio model languages — LayoutSpec, PSM and PPS

Arrolio models are the contract; JSON is one projection, and the **model
languages** are the human-readable projections:

- **LayoutSpec language** (`layoutspec`, the "loom" dialect) — the layout
  language: page masters, styles, rules with selectors, streams, annotation
  lanes, generated constructs, layers, hierarchy and publication.
- **PSM language** (`psm`) — the Paged Stream Model: pages, regions, boxes,
  lines, runs, streams/fragments, anchors, structure tree, placed annotations,
  diagnostics.
- **PPS language** (`pps`) — the Page Presentation Stream: one page's ordered
  drawing operations and resources.

All are lossless (`parse(print(model)) == model`), canonical and
deterministic: printing a model always produces the same text. Bare words and
quoted strings both project to JSON strings in the model; bare words are the
canonical spelling for enum-like values.

## Shared syntax

The syntax is defined by a **PARG grammar**
(`crates/arrolio/grammars/arrolio-model.parg`, Parsanol edition 2) and
parsed through its sealed artifact
`crates/arrolio/grammars/artifacts/arrolio-model.json`
(`parsanol::PargArtifact`) — the grammar, not a hand-written parser, is the
syntax authority. Re-bake the artifact after editing the grammar:

```bash
parsanol parg test crates/arrolio/grammars/arrolio-model.parg
parsanol parg compile crates/arrolio/grammars/arrolio-model.parg \
  -o crates/arrolio/grammars/artifacts/arrolio-model.json
```

EBNF:

```ebnf
document  = dialect, string, "{", fields, "}" ;
dialect   = "layoutspec" | "psm" | "pps" ;
fields    = { (word | string), ":", value, [ "," ] } ;
value     = string | number | "true" | "false" | "null" | word
          | list | map | call | form ;
list      = "[", [ value, { [ "," ], value }, [ "," ] ], "]" ;
map       = "{", fields, "}" ;
call      = word, "(", [ value, { [ "," ], value } ], ")" ;
form      = word, "{", fields, "}" ;
word      = ident ;
ident     = ( letter | "_" ), { letter | digit | "_" | "." | "-" } ;
string    = '"', { char | escape }, '"' ;
number    = [ "-" ], digit, { digit }, [ ".", digit, { digit } ],
            [ ("e" | "E"), [ "+" | "-" ], digit, { digit } ] ;
```

- `#` and `//` start end-of-line comments; whitespace is insignificant.
- Strings use JSON escapes (`\"`, `\\`, `\n`, `\t`, `\uXXXX`, …).
- Every dialect shares value constructors for geometry:

| Constructor | JSON value |
|---|---|
| `rect(x, y, width, height)` | `{x, y, width, height}` |
| `point(x, y)` | `{x, y}` |
| `size(width, height)` | `{width, height}` |
| `grid(char_pitch, line_pitch, chars_per_line, lines_per_page)` | `{char_pitch, line_pitch, chars_per_line, lines_per_page}` |
| `range(start, end)` | `[start, end]` |
| `M(x, y)`, `L(x, y)`, `C(x1, y1, x2, y2, x3, y3)`, `Q(x1, y1, x2, y2)`, `Z()` | path command `{op, points}` |

Field names match the JSON contract (`media_box`, `page_master`, `struct_id`,
`break`, …). Tagged variants are written as forms named after their tag value
(`text_block { … }`, `draw_shape { … }`).

## LayoutSpec language (`layoutspec`, "loom")

Top-level fields: `page_masters`, `styles`, `rules`, `streams`,
`annotation_lanes`, `generated`, `layers`, `hierarchy`, `publication`. The
document header carries the schema id (always `arrolio.layoutspec`) and schema
version. It is a typed, human-readable DSL for the layout language: rules
select content roles (never a foreign content syntax), and unsupported
constructs are typed diagnostics.

The canonical projection spells size and character-grid objects as `size(...)`
and `grid(...)` calls; `rect(...)`, `point(...)`, `range(...)` and path
commands are accepted wherever their JSON shapes fit. Unknown fields in closed
model shapes (page masters, regions, columns, rules, streams, lanes,
counters/string-set/bookmarks, layers, hierarchy levels) and unknown
forms/constructors raise a typed language error; open shapes (`styles`
values, `generated`, `targets` items, `publication` and arbitrary maps)
preserve extra properties.

```
layoutspec "0.1.0" {
  page_masters: {
    body: {
      size: A4
      margins: {top: 72, right: 72, bottom: 72, left: 72}
      bleed: 0
      regions: {
        body: {name: "body", side: body, extent: 451.28, alignment: justify}
        footnote: {name: "footnote", side: body, extent: 100, alignment: left}
      }
      columns: {count: 2, gap: 18, rule: {width: 0.5, color: "#000000", style: "solid"}}
      character_grid: grid(11.0, 18.0, 40, 30)
    }
  }
  styles: {
    body: {font: "Times-Roman", size: 11, leading: 14, align: justify}
    heading: {font: "Times-Bold", size: 14, decoration: underline}
  }
  rules: [
    {selector: "paragraph:first", style: {font: "Times-Roman", size: 11}}
    {selector: "heading:nth(2), caption", style: {font: "Times-Bold", size: 14}}
  ]
  streams: [
    {flow: body, target: ["body"]}
    {flow: footnote, target: ["footnote"]}
    {flow: "running:header", target: "body"}
  ]
  annotation_lanes: {
    pron: {lane: over, size_ratio: 0.5, gap: 1, orientation: upright, collision: stack, allow_break: false}
  }
  generated: {
    counters: [{name: "page", style: "decimal"}]
    string_set: [{name: "section-title", selector: heading}]
    targets: [{name: "page-ref", selector: heading, format: "decimal"}]
    bookmarks: [{selector: heading, level: 1}]
  }
  layers: [{id: "layer-main", name: "Main", default: true}]
  hierarchy: {levels: [{name: "part", toc: true}, {name: "chapter", numbering: "roman", toc: true}]}
  publication: {
    title: "Example Bulletin"
    languages: ["en", "fr"]
    content_types: ["article", {kind: "column", page_template: "column"}]
    templates: {article: {page_master: "body"}}
  }
}
```

- Selectors are quoted strings: `name`, `name:first`, `name:left`,
  `name:right`, `name:nth(2)`, and comma-separated lists (`"caption, note"`).
- Stream flows are `body`, `footnote`, `float`, `annotation` or
  `"running:<name>"`; targets are a region name or a list of region names.
- Lengths are bare numbers (points) or `{value: 10.0, unit: mm}`.
- `annotation_lanes` map a lane name to a `LaneSpec` (`lane`: `over`,
  `under`, `inline_after`, `margin`, `marks`, `interlinear`, `marker`,
  `side-line`, `annotation`).
- `character_grid` uses the `grid(...)` constructor (Han 字格/行格).

## PSM language

Top-level fields: `document`, `pages`, `streams`, `anchors`, `structure`,
`annotations`, `diagnostics`.

```
psm "0.1.0" {
  document: {id: "doc-minimal", title: "Minimal document", lang: "en", direction: ltr}
  pages: [
    page {
      id: "page-1"
      number: 1
      page_master: "body"
      media_box: rect(0.0, 0.0, 595.28, 841.89)
      regions: [
        region {
          name: "body"
          rect: rect(72.0, 72.0, 451.28, 697.89)
          items: [
            text_block {
              id: "block-1"
              role: "paragraph"
              rect: rect(72.0, 72.0, 451.28, 14.0)
              lines: [
                line {
                  id: "line-1"
                  baseline: point(72.0, 84.0)
                  size: size(100.0, 14.0)
                  items: [
                    text_run {
                      id: "run-1"
                      font: "Times-Roman"
                      size: 11.0
                      text: "Hello, World!"
                      advances: [3.5, 3.5]
                      direction: ltr
                      orientation: upright
                    }
                  ]
                  align: left
                }
              ]
            }
          ]
        }
      ]
    }
  ]
  streams: [
    stream {
      id: "stream-body"
      flow: body
      fragments: [
        fragment {
          id: "frag-1"
          page: 1
          region: "body"
          item_range: range(0, 1)
          break: none
        }
      ]
    }
  ]
  anchors: [
    anchor {
      id: "anchor-1"
      source: {node: "block-1", offset_range: range(0, 13)}
      page: 1
      box: "block-1"
      glyph_range: range(0, 13)
      kind: structure
    }
  ]
  structure: structure {
    id: "struct-root"
    role: "Document"
    namespace: SSN_2_0
    children: [
      structure {
        id: "struct-p"
        role: "P"
        namespace: SSN_2_0
        children: [
          box_ref { box: "block-1" }
        ]
      }
    ]
  }
  annotations: [
    annotation {
      annotation: "ann-1"
      kind: pron
      anchor: "anchor-1"
      lane: over
      rect: rect(72.0, 60.0, 20.0, 10.0)
    }
  ]
  diagnostics: []
}
```

### PSM forms

| Form | JSON tag / purpose |
|---|---|
| `page`, `region`, `stream`, `fragment`, `anchor`, `structure`, `box_ref`, `annotation`, `diagnostic`, `row`, `cell` | plain record forms |
| `text_block`, `line`, `text_run`, `inline_box`, `path_run`, `image_run`, `image`, `path`, `table`, `group` | `"type"` tagged box/run variants |

Nested lists carry typed forms: `regions: [ region { … } ]`,
`items: [ text_block { … } ]`, `lines: [ line { … } ]`,
`children: [ structure { … }, box_ref { … } ]`.

## PPS language

Top-level fields: `page`, `ops`, `resources`.

```
pps "0.1.0" {
  page: {number: 1, page_master: "body"}
  ops: [
    draw_shape {
      shape: rect
      rect: rect(72.0, 72.0, 451.28, 0.5)
      style: {color: "#000000"}
    }
    begin_marked_content {tag: "P", mcid: 0, struct_id: "struct-p"}
    glyph_text {
      font: "F1"
      text: "He"
      advances: [7.3, 6.1]
      direction: ltr
      orientation: upright
      baseline: point(72.0, 84.0)
      size: 11.0
    }
    end_marked_content
    begin_annotation {kind: link, id: "ann-link-1", rect: rect(72.0, 72.0, 40.0, 14.0), target: "https://example.org"}
    end_annotation {id: "ann-link-1"}
  ]
  resources: {
    fonts: {F1: {name: "Times-Roman", subset: true, embedded: true}}
    images: {I1: {format: png, ref: "assets/fig1.png", width: 100, height: 50}}
    colours: {black: "#000000"}
    layers: {commentary: {name: "Commentary", default_visible: false}}
  }
}
```

### PPS ops

| Form | JSON |
|---|---|
| `draw_shape { shape: … rect: … style: … }` | `{op: "draw", body: {kind: "shape", …}}` |
| `draw_path { path: [M(…), L(…), Z()] style: … }` | `{op: "draw", body: {kind: "path", …}}` |
| `draw_image { image: "I1" rect: … }` | `{op: "draw", body: {kind: "image", …}}` |
| `glyph_text { font: … advances: … direction: … orientation: … baseline: … }` | `{op: "glyph_text", run: {…}}` |
| `begin_marked_content { tag: … mcid: … struct_id: … }` | `{op: "begin_marked_content", …}` |
| `end_marked_content` | `{op: "end_marked_content"}` |
| `begin_annotation { kind: link\|field … }` | `{op: "begin_annotation", …}` |
| `end_annotation { id: … }` | `{op: "end_annotation", …}` |
| `begin_layer { layer: … name: … }` | `{op: "begin_layer", …}` |
| `end_layer { layer: … }` | `{op: "end_layer", …}` |

## Rust API

```rust
use arrolio::language::{
    parse_layoutspec, parse_pps, parse_psm, print_layoutspec, print_pps, print_psm,
};

let text = print_psm(&document)?;          // canonical PSM source
let parsed = parse_psm(&text)?;            // typed LayoutDocument

let pps_text = print_pps(&page)?;          // canonical PPS source
let page = parse_pps(&pps_text)?;          // typed PagePresentation

let loom_text = print_layoutspec(&spec)?;  // canonical LayoutSpec ("loom") source
let spec = parse_layoutspec(&loom_text)?;  // typed LayoutSpec
```

Syntax errors are typed `ModelError::Language { line, column, message }`;
conversion errors (unknown field/form/constructor) are `ModelError::Language`
with a message naming the offending construct.
