# Render preview and visual-diff audit (DesignCraft `crates/render`)

Status: 2027-01-01, tracking arrolio-rs#196. Source audited: DesignCraft
`crates/render` (13,827 LOC, `vello_cpu` raster preview, image decoding,
proofing and PDF raster fallback). Decision vocabulary: **port** (copied or
clean-room reimplemented in Arrolio with attribution), **share** (capability
belongs to eikogram-pdf / preview tooling; Arrolio consumes its output), or
**skip** (UI-only or out of core scope).

## Module decisions

| DesignCraft module | Capability | Decision | Rationale / Arrolio home |
|---|---|---|---|
| `lib.rs`, `driver.rs`, `types.rs`, `prepare.rs`, `draw.rs` | Spread → premultiplied RGBA via `vello_cpu`, view transforms, frame/fx setup | skip | UI/preview rasterizer; Arrolio emits PSM/PPS and PDF via eikogram-pdf; no `vello_cpu` dependency added. |
| `decode.rs` | `image_size`, `image_mime`, PNG decode/premultiply, reduction | port (subset) | Header-only MIME/dimension probes and PNG RGBA decode live in `harness::image_probe` and `harness::visual_diff::RasterImage`; includes DesignCraft bounds (`MAX_SIDE = 65024`, `MAX_PIXELS = 2^29`). Vector/PDF/EPS decoding stays shared. |
| `export_image.rs` | Deterministic PNG/JPEG export, RGB/gray/CMYK image color, DPI metadata | port (subset) | `RasterImage::to_png_bytes`, `to_rgb_on_white`, `to_gray` provide deterministic 8-bit RGBA/gray export. JPEG/CMYK encoding and ICC profile export are **shared** with eikogram-pdf (`eikogram-pdf#53` prepress). |
| `images.rs` | Multi-format raster decode/resample, CMYK/CMYK JPEG, SVG/EPS proxies | share | eikogram-pdf image pipeline / preview consumers own decoding and resampling; Arrolio keeps only bounded PNG decode and header probes. |
| `color.rs`, `colorize.rs`, `blendspace.rs`, `fx.rs` | Color proofing, overprint simulation, blend spaces, effects | share | Color/proofing/prepress semantics belong to eikogram-pdf (DesignCraft `crates/pdf` + geom port, eikogram-pdf#52/#53). |
| `pdf_raster.rs`, `pdf_bounds.rs`, `pdf_layers.rs` | PDF page rasterization, crop/box resolution, layer visibility | share | PDF parsing/rasterization and boxes belong to eikogram-pdf; existing `harness::pixel_diff` rasterizes PDFs through `pdftoppm` at the harness boundary. |
| `glyphs.rs`, `text.rs`, `stroke.rs`, `grid.rs`, `damage.rs`, `proxy.rs` | Glyph/stroke outlines, text run rendering, UI grid, damage regions, proxies | skip | UI rendering details; Arrolio's PPS lowering already resolves glyph runs and strokes for PDF output. |
| `tests.rs` | Renderer and diff golden tests | port (selected cases) | Visual-diff behavior tests ported to `tests/visual_diff.rs` (identical images, tolerance boundaries, diff mask determinism, bounds/typed errors). |

## New Arrolio harness surface

- `arrolio::harness::image_probe`: `image_mime` (PNG, JPEG, GIF, WebP, BMP,
  TIFF, PDF, PostScript, SVG), header-only `image_dimensions` for raster
  formats (PNG, JPEG, GIF, BMP, WebP VP8X/VP8/VP8L) with no full decode and
  no new dependencies.
- `arrolio::harness::visual_diff`: `RasterImage` (bounded PNG decode/encode,
  white-composited RGB, Rec. 601 luma, crop), `compare_rasters` /
  `compare_png_bytes` (pixel-level similarity, differing pixels, mean
  absolute error, max channel difference, configurable channel tolerance),
  and `diff_mask` / `diff_mask_png` (deterministic red-on-white mismatch mask).

## Visual-diff harness workflow

Batch, streaming, frame/IDML and FO outputs are rendered to PDF by their
production paths and rasterized to PNG at a fixed DPI (`harness::pixel_diff`
uses `pdftoppm`), then compared with `compare_png_bytes` /
`diff_mask_png`. Identical inputs produce byte-identical PNG and mask bytes,
so the comparison is deterministic across runs and runtimes. Color proofing
and prepress checks remain in eikogram-pdf's verification suite.
