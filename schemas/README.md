# Arrolio model schemas (v0)

The model is the contract. These JSON Schemas (Draft 2020-12) define the four layers of the paged-media stack, plus the shared diagnostic surface:

| File | Model | Design doc |
|---|---|---|
| `content.schema.json` | Content (semantic document, anchored annotations) | `01-content-model.md`, `13-audit-hanology-tc.md` |
| `layoutspec.schema.json` | LayoutSpec (typed layout language) | `02-layout-language.md`, `14-magazine-academic-article-layouts.md` |
| `psm.schema.json` | Paged Stream Model (engine IR) | `03-paged-stream-model.md` |
| `pps.schema.json` | Page Presentation Stream (rendering model) | `04-rendering-model.md` |
| `diagnostics.schema.json` | `diagnostics.json` artifact + shared `Diagnostic` | `03`, `07`, `08`, `13` |
| `common.schema.json` | shared defs (geometry, ids, styles, hierarchy, grids) | — |
| `diagnostic-codes.json` | one stable diagnostic code registry for every stage | `03`, `07`, `08`, `13` |
| `annotation-kinds.json` | open annotation kind registry (CHAM 21-kind model; 20 built-ins pinned from `cham-js`) | `09-annotation-lanes-han.md`, `13` |

`fixtures/<model>/valid-*.json` must validate; `fixtures/<model>/invalid-*.json` must not.

## Envelope and versioning

Every document carries a two-field envelope:

```json
{ "schema": "arrolio.psm", "schema_version": "0.1.0" }
```

- `schema` is a const naming the model (`arrolio.content`, `arrolio.layoutspec`, `arrolio.psm`, `arrolio.pps`, `arrolio.diagnostics`).
- `schema_version` is SemVer. The current version of every schema is **0.1.0** (const in the schema).

### Migration policy

1. **Same major.** Additive, optional properties and new enum values in open registries are non-breaking. Consumers MUST tolerate unknown optional properties they do not recognise (except where a schema sets `additionalProperties: false`).
2. **Minor.** Optional fields, new defs, new diagnostic codes. Existing documents stay valid.
3. **Major.** Any removal, rename, type change, or new required field. A major bump ships a migration note (`schemas/MIGRATIONS.md`) and the loader rejects documents of the old major.
4. **Reject, never guess.** A document whose `schema_version` major is not supported must be rejected with a typed diagnostic (`ARO-PSM-*`/`ARO-CONTENT-*`), never silently coerced.
5. **Diagnostic codes are append-only.** Once published, a code's meaning is frozen; a retired code stays in `diagnostic-codes.json` with a `deprecated: true` flag.

## Canonical geometry

- Units: **points** (1/72 in). Bare numbers in LayoutSpec lengths are points; `{ "value": n, "unit": "mm" }` carries another unit.
- Page space: origin **top-left of the media box**, x → right, y → down.
- Every PSM coordinate is **resolved** on output; no length survives to a renderer.
- Ids are stable and deterministic strings; they never contain volatile data (timestamps, object ids).
- `layout.json` serialization is canonical JSON with sorted keys (see `Arrolio::Harness::LayoutJsonDiff.canonical_json`).

## Diagnostics

The loss ledger (`diagnostics.json`, schema `diagnostics.schema.json`) is an array of `{ code, severity, message, source? }`. Codes come from the single registry `diagnostic-codes.json` and match `^ARO-[A-Z]+-[0-9]{3}$`.

| Stage | Prefix | Emitters |
|---|---|---|
| content | `ARO-CONTENT-*` | content adapters, annotation resolution (`01`, `13`) |
| layoutspec | `ARO-LAYOUTSPEC-*` | LayoutSpec validation (`02`, `14`) |
| engine | `ARO-ENGINE-*` | fragmentation, keep relaxation, resolution loop (`03`) |
| psm | `ARO-PSM-*` | PSM emission and validation (`03`) |
| pps | `ARO-PPS-*` | PSM → PPS lowering (`04`) |
| renderer | `ARO-RENDER-*` | renderers (`04`) |
| frontend-fo | `ARO-FO-*` | XSL-FO 1.1 front end (`08`) |
| frontend-css | `ARO-CSS-*` | CSS Paged Media evaluator (`07`) |

**No silent drops:** a construct a front end or stage cannot express emits a typed code. Unknown annotation kinds are *not* a loss — they are data from the open registry (`annotation-kinds.json`) and round-trip unchanged.

## Validation

Schema validation is development/test tooling (the gem itself has no JSON Schema runtime dependency). `json_schemer` is a development dependency used by the specs and the `rake schema:validate` task:

```bash
bundle exec rake schema:validate          # validate every fixture
bundle exec rspec spec/arrolio/schema     # schema contract specs
bundle exec rspec spec/arrolio/harness/layout_json_diff_spec.rb
```

The golden `layout.json` diff harness is `Arrolio::Harness::LayoutJsonDiff` (`lib/arrolio/harness/layout_json_diff.rb`) with the CLI `scripts/layout_json_diff.rb`:

```bash
bundle exec ruby scripts/layout_json_diff.rb golden.json actual.json
```
