//! Classical Chinese book page furniture (古籍版式) emission.
//!
//! Resolves [`PageMaster::furniture`] into PSM [`BoxItem`]s: the 版框 frame,
//! 界行 column rules, 版心 leaf-center strip, 魚尾 fish-tail marks, 書眉
//! running head and 牌記 colophon. All geometry is in PSM canonical space
//! (points, top-left origin, `y` down) and derives from the page's body
//! region rectangle, so it shares the coordinate space of every other PSM
//! item.

use crate::common::{Alignment, CharacterGrid, PathCommand, PathOp, Rect, Style, WritingMode};
use crate::flowables::{TextFlowable, TextStyle};
use crate::geometry::length_to_pt;
use crate::layoutspec::{
    ColophonCorner, ColophonSpec, ColumnRulesSpec, FishTailPosition, FishTailSpec, FrameSpec,
    LeafCenterSide, LeafCenterSpec, PageMaster, RunningHeadSpec,
};
use crate::psm::{BoxItem, Path, TextBlock};

const DEFAULT_COLOR: &str = "#000000";
const DEFAULT_FRAME_STROKE_WIDTH: f64 = 1.0;
const DEFAULT_FRAME_GAP: f64 = 2.0;
const DEFAULT_RULE_WIDTH: f64 = 0.5;
const DEFAULT_FISH_TAIL_SIZE: f64 = 12.0;
/// Default leaf-center strip width as a fraction of the frame width.
const DEFAULT_LEAF_CENTER_WIDTH_RATIO: f64 = 0.08;
const DEFAULT_FURNITURE_FONT_SIZE: f64 = 9.0;
/// Vertical gap between the frame's top edge and the 書眉 running head.
const RUNNING_HEAD_GAP: f64 = 4.0;
/// Default colophon box width as a fraction of the frame width.
const COLOPHON_BOX_WIDTH_RATIO: f64 = 0.35;
const FURNITURE_FONT: &str = "Helvetica";

const ROLE_FRAME: &str = "page-furniture-frame";
const ROLE_FRAME_INNER: &str = "page-furniture-frame-inner";
const ROLE_COLUMN_RULE: &str = "page-furniture-column-rule";
const ROLE_LEAF_CENTER: &str = "page-furniture-leaf-center";
const ROLE_FISHTAIL: &str = "page-furniture-fishtail";
const ROLE_RUNNING_HEAD: &str = "page-furniture-running-head";
const ROLE_COLOPHON: &str = "page-furniture-colophon";

/// Emits the page's classical furniture items in deterministic order:
/// frame (outer, inner), leaf center strip (and its text), column rules,
/// fish tails (top, bottom), running head, colophon (box, text).
///
/// Returns an empty list when the page master declares no furniture.
pub(crate) fn emit_page_furniture(
    page_number: u32,
    page_height: f64,
    body: Rect,
    master: &PageMaster,
    writing_mode: WritingMode,
    title: &str,
    character_grid: Option<CharacterGrid>,
) -> Vec<BoxItem> {
    let Some(config) = master.furniture.as_ref() else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let frame_area = frame_rect(body, config.frame.as_ref());
    if let Some(frame) = config.frame.as_ref() {
        emit_frame(&mut items, page_number, frame_area, frame);
    }
    let strip = config
        .leaf_center
        .as_ref()
        .map(|leaf| leaf_center_strip(frame_area, leaf));
    if let (Some(leaf), Some(strip)) = (config.leaf_center.as_ref(), strip) {
        emit_leaf_center(
            &mut items,
            page_number,
            page_height,
            strip,
            leaf,
            character_grid,
        );
    }
    if let Some(rules) = config.column_rules.as_ref() {
        if rules.enabled != Some(false) {
            emit_column_rules(
                &mut items,
                page_number,
                frame_area,
                master,
                writing_mode,
                rules,
            );
        }
    }
    if let Some(fish) = config.fish_tail.as_ref() {
        emit_fish_tails(&mut items, page_number, frame_area, strip, fish);
    }
    if let Some(head) = config.running_head.as_ref() {
        emit_running_head(
            &mut items,
            page_number,
            page_height,
            frame_area,
            head,
            title,
            character_grid,
        );
    }
    if let Some(colophon) = config.colophon.as_ref() {
        emit_colophon(
            &mut items,
            page_number,
            page_height,
            frame_area,
            writing_mode,
            colophon,
            character_grid,
        );
    }
    items
}

/// The 版框 rectangle: the body region expanded outward by the frame
/// `inset` (default 0, flush with the body). Falls back to the body rect
/// when the inset yields a non-drawable rectangle.
fn frame_rect(body: Rect, frame: Option<&FrameSpec>) -> Rect {
    let inset = frame
        .and_then(|spec| spec.inset.as_ref())
        .and_then(length_to_pt)
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let expanded = Rect {
        x: body.x - inset,
        y: body.y - inset,
        width: body.width + 2.0 * inset,
        height: body.height + 2.0 * inset,
    };
    if rect_is_drawable(&expanded) {
        expanded
    } else {
        body
    }
}

fn emit_frame(items: &mut Vec<BoxItem>, page: u32, rect: Rect, spec: &FrameSpec) {
    if !rect_is_drawable(&rect) {
        return;
    }
    let stroke_width = positive(spec.stroke_width).unwrap_or(DEFAULT_FRAME_STROKE_WIDTH);
    let color = spec
        .color
        .clone()
        .unwrap_or_else(|| DEFAULT_COLOR.to_string());
    let style = stroke_style(&color, stroke_width);
    items.push(path_item(
        format!("pg{page}-furniture-frame"),
        ROLE_FRAME,
        rect,
        rect_path(&rect),
        style.clone(),
    ));
    if spec.double == Some(true) {
        let gap = positive(spec.gap).unwrap_or(DEFAULT_FRAME_GAP);
        let inner = Rect {
            x: rect.x + gap,
            y: rect.y + gap,
            width: rect.width - 2.0 * gap,
            height: rect.height - 2.0 * gap,
        };
        if rect_is_drawable(&inner) {
            items.push(path_item(
                format!("pg{page}-furniture-frame-inner"),
                ROLE_FRAME_INNER,
                inner,
                rect_path(&inner),
                style,
            ));
        }
    }
}

/// The 版心 leaf-center strip inside the frame/body area.
fn leaf_center_strip(area: Rect, spec: &LeafCenterSpec) -> Rect {
    let default_width = area.width * DEFAULT_LEAF_CENTER_WIDTH_RATIO;
    let width = positive(spec.width)
        .unwrap_or(default_width)
        .min(area.width.max(0.0));
    let width = if width > 0.0 { width } else { area.width };
    let x = match spec.side.unwrap_or(LeafCenterSide::Center) {
        LeafCenterSide::Start => area.x,
        LeafCenterSide::End => area.x + area.width - width,
        LeafCenterSide::Center => area.x + (area.width - width) / 2.0,
    };
    Rect {
        x,
        y: area.y,
        width,
        height: area.height,
    }
}

fn emit_leaf_center(
    items: &mut Vec<BoxItem>,
    page: u32,
    page_height: f64,
    strip: Rect,
    spec: &LeafCenterSpec,
    character_grid: Option<CharacterGrid>,
) {
    if !rect_is_drawable(&strip) {
        return;
    }
    items.push(path_item(
        format!("pg{page}-furniture-leaf-center"),
        ROLE_LEAF_CENTER,
        strip,
        rect_path(&strip),
        stroke_style(DEFAULT_COLOR, DEFAULT_RULE_WIDTH),
    ));
    let Some(text) = spec.text.as_deref().filter(|text| !text.is_empty()) else {
        return;
    };
    let size = positive(spec.size).unwrap_or(DEFAULT_FURNITURE_FONT_SIZE);
    if let Some((style, flowable, height)) =
        laid_out_text(text, size, Alignment::Center, strip.width)
    {
        let top = strip.y + ((strip.height - height) / 2.0).max(0.0);
        if let Some(block) = place_text(
            format!("pg{page}-furniture-leaf-center-text"),
            ROLE_LEAF_CENTER,
            &style,
            &flowable,
            strip.x,
            top,
            strip.width,
            page,
            page_height,
            character_grid,
        ) {
            items.push(BoxItem::TextBlock(block));
        }
    }
}

fn emit_column_rules(
    items: &mut Vec<BoxItem>,
    page: u32,
    area: Rect,
    master: &PageMaster,
    writing_mode: WritingMode,
    spec: &ColumnRulesSpec,
) {
    let count = column_count(spec, master, writing_mode, area.width);
    if count < 2 {
        return;
    }
    let inset = spec
        .inset
        .as_ref()
        .and_then(length_to_pt)
        .filter(|value| value.is_finite())
        .unwrap_or(0.0);
    let rules_area = inset_rect(area, inset);
    if !rect_is_drawable(&rules_area) {
        return;
    }
    let width = positive(spec.width).unwrap_or(DEFAULT_RULE_WIDTH);
    let color = spec
        .color
        .clone()
        .unwrap_or_else(|| DEFAULT_COLOR.to_string());
    let style = stroke_style(&color, width);
    let column_width = rules_area.width / f64::from(count);
    for boundary in 1..count {
        let x = rules_area.x + f64::from(boundary) * column_width;
        let rect = Rect {
            x,
            y: rules_area.y,
            width: 0.0,
            height: rules_area.height,
        };
        items.push(path_item(
            format!("pg{page}-furniture-rule-{boundary}"),
            ROLE_COLUMN_RULE,
            rect,
            line_path(x, rules_area.y, rules_area.y + rules_area.height),
            style.clone(),
        ));
    }
}

/// Column count for 界行 derivation: explicit `count`, else
/// `PageMaster.columns.count`, else for vertical writing the character
/// grid's `line_pitch` across the area width (the vertical column advance),
/// else 1.
fn column_count(
    spec: &ColumnRulesSpec,
    master: &PageMaster,
    writing_mode: WritingMode,
    area_width: f64,
) -> u32 {
    if let Some(count) = spec.count.filter(|count| *count >= 1) {
        return count;
    }
    if let Some(count) = master
        .columns
        .as_ref()
        .map(|columns| columns.count)
        .filter(|count| *count >= 1)
    {
        return count;
    }
    if writing_mode.vertical() && area_width.is_finite() && area_width > 0.0 {
        if let Some(grid) = master.character_grid.filter(CharacterGrid::is_valid) {
            let columns = (area_width / grid.line_pitch).floor();
            if columns.is_finite() && columns >= 2.0 && columns <= f64::from(u32::MAX) {
                return columns as u32;
            }
        }
    }
    1
}

fn emit_fish_tails(
    items: &mut Vec<BoxItem>,
    page: u32,
    area: Rect,
    strip: Option<Rect>,
    spec: &FishTailSpec,
) {
    if !rect_is_drawable(&area) {
        return;
    }
    let size = positive(spec.size).unwrap_or(DEFAULT_FISH_TAIL_SIZE);
    let height = size.min(area.height).max(0.0);
    if height <= 0.0 {
        return;
    }
    let (x, width) = match strip.filter(rect_is_drawable) {
        Some(strip) => (strip.x, strip.width),
        None => {
            let width = size.min(area.width).max(0.0);
            (area.x + (area.width - width) / 2.0, width)
        }
    };
    if width <= 0.0 {
        return;
    }
    let style = if spec.filled.unwrap_or(true) {
        fill_style(DEFAULT_COLOR)
    } else {
        stroke_style(DEFAULT_COLOR, DEFAULT_RULE_WIDTH)
    };
    let position = spec.position.unwrap_or_default();
    if matches!(position, FishTailPosition::Top | FishTailPosition::Both) {
        let rect = Rect {
            x,
            y: area.y,
            width,
            height,
        };
        items.push(path_item(
            format!("pg{page}-furniture-fishtail-top"),
            ROLE_FISHTAIL,
            rect,
            fishtail_path(rect, true),
            style.clone(),
        ));
    }
    if matches!(position, FishTailPosition::Bottom | FishTailPosition::Both) {
        let rect = Rect {
            x,
            y: area.y + area.height - height,
            width,
            height,
        };
        items.push(path_item(
            format!("pg{page}-furniture-fishtail-bottom"),
            ROLE_FISHTAIL,
            rect,
            fishtail_path(rect, false),
            style,
        ));
    }
}

/// A symmetric 魚尾 fish-tail polygon: a rectangle with a V-notch cut from
/// the edge facing the center of the leaf. `top` puts the notch on the
/// bottom edge; the bottom tail mirrors it.
fn fishtail_path(rect: Rect, top: bool) -> Vec<PathCommand> {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = x0 + rect.width;
    let y1 = y0 + rect.height;
    let cx = x0 + rect.width / 2.0;
    let points = if top {
        vec![
            [x0, y0],
            [x1, y0],
            [x1, y1],
            [cx, y0 + rect.height * 0.45],
            [x0, y1],
        ]
    } else {
        vec![
            [x0, y1],
            [x1, y1],
            [x1, y0],
            [cx, y0 + rect.height * 0.55],
            [x0, y0],
        ]
    };
    polygon_path(&points)
}

fn emit_running_head(
    items: &mut Vec<BoxItem>,
    page: u32,
    page_height: f64,
    area: Rect,
    spec: &RunningHeadSpec,
    title: &str,
    character_grid: Option<CharacterGrid>,
) {
    let text = expand_running_head(&spec.text, page, title, spec.volume.as_deref());
    if text.is_empty() || !rect_is_drawable(&area) {
        return;
    }
    let size = positive(spec.size).unwrap_or(DEFAULT_FURNITURE_FONT_SIZE);
    let align = spec.align.unwrap_or(Alignment::Center);
    let width = area.width;
    if let Some((style, flowable, height)) = laid_out_text(&text, size, align, width) {
        let top = (area.y - RUNNING_HEAD_GAP - height).max(0.0);
        if let Some(block) = place_text(
            format!("pg{page}-furniture-running-head"),
            ROLE_RUNNING_HEAD,
            &style,
            &flowable,
            area.x,
            top,
            width,
            page,
            page_height,
            character_grid,
        ) {
            items.push(BoxItem::TextBlock(block));
        }
    }
}

fn expand_running_head(template: &str, page: u32, title: &str, volume: Option<&str>) -> String {
    template
        .replace("{title}", title)
        .replace("{volume}", volume.unwrap_or(""))
        .replace("{page}", &page.to_string())
}

fn emit_colophon(
    items: &mut Vec<BoxItem>,
    page: u32,
    page_height: f64,
    area: Rect,
    writing_mode: WritingMode,
    spec: &ColophonSpec,
    character_grid: Option<CharacterGrid>,
) {
    let text = spec.text.as_deref().filter(|text| !text.is_empty());
    if text.is_none() && spec.rect.is_none() {
        return;
    }
    let size = positive(spec.size).unwrap_or(DEFAULT_FURNITURE_FONT_SIZE);
    let box_rect = match spec.rect {
        Some(rect) => rect,
        None => {
            if !rect_is_drawable(&area) {
                return;
            }
            let corner = spec.corner.unwrap_or(if writing_mode.vertical() {
                ColophonCorner::BottomLeft
            } else {
                ColophonCorner::BottomRight
            });
            let width = (area.width * COLOPHON_BOX_WIDTH_RATIO).min(area.width);
            let height = match text {
                Some(text) => laid_out_text(text, size, Alignment::Center, width)
                    .map(|(_, _, height)| height)
                    .unwrap_or(size * 1.2),
                None => size * 1.2,
            };
            let x = match corner {
                ColophonCorner::BottomLeft | ColophonCorner::TopLeft => area.x,
                ColophonCorner::BottomRight | ColophonCorner::TopRight => {
                    area.x + area.width - width
                }
            };
            let y = match corner {
                ColophonCorner::TopLeft | ColophonCorner::TopRight => area.y,
                ColophonCorner::BottomLeft | ColophonCorner::BottomRight => {
                    area.y + area.height - height
                }
            };
            let max_y = (area.y + area.height - height).max(area.y);
            Rect {
                x,
                y: y.clamp(area.y, max_y),
                width,
                height,
            }
        }
    };
    if !rect_is_drawable(&box_rect) {
        return;
    }
    items.push(path_item(
        format!("pg{page}-furniture-colophon-box"),
        ROLE_COLOPHON,
        box_rect,
        rect_path(&box_rect),
        stroke_style(DEFAULT_COLOR, DEFAULT_RULE_WIDTH),
    ));
    if let Some(text) = text {
        if let Some((style, flowable, _)) =
            laid_out_text(text, size, Alignment::Center, box_rect.width)
        {
            if let Some(block) = place_text(
                format!("pg{page}-furniture-colophon"),
                ROLE_COLOPHON,
                &style,
                &flowable,
                box_rect.x,
                box_rect.y,
                box_rect.width,
                page,
                page_height,
                character_grid,
            ) {
                items.push(BoxItem::TextBlock(block));
            }
        }
    }
}

/// Builds the text style and flowable for a furniture text block and
/// returns the laid-out height at `width`.
fn laid_out_text(
    text: &str,
    size: f64,
    align: Alignment,
    width: f64,
) -> Option<(TextStyle, TextFlowable, f64)> {
    if text.is_empty() || !size.is_finite() || size <= 0.0 || !width.is_finite() || width <= 0.0 {
        return None;
    }
    let style = TextStyle {
        font_name: FURNITURE_FONT.to_string(),
        font_size: size,
        align,
        ..TextStyle::default()
    };
    let run = style.run(text.to_string());
    let flowable = TextFlowable::new(vec![run], style.clone());
    let height = flowable.height(width);
    (height.is_finite() && height > 0.0).then_some((style, flowable, height))
}

/// Lays out a furniture text block with its top edge at canonical `top`
/// (PSM canonical space: top-left origin, `y` down) and converts it to a
/// PSM [`TextBlock`] carrying `id` and `role`.
#[allow(clippy::too_many_arguments)]
fn place_text(
    id: String,
    role: &str,
    style: &TextStyle,
    flowable: &TextFlowable,
    x: f64,
    top: f64,
    width: f64,
    page: u32,
    page_height: f64,
    character_grid: Option<CharacterGrid>,
) -> Option<TextBlock> {
    let (placed, _) = flowable.emit(x, page_height - top, width);
    let placed = placed?;
    let (mut block, _) =
        crate::engine::to_psm_block(&placed, style, &id, page, page_height, character_grid);
    block.role = Some(role.to_string());
    Some(block)
}

fn path_item(id: String, role: &str, rect: Rect, path: Vec<PathCommand>, style: Style) -> BoxItem {
    BoxItem::Path(Path {
        id,
        role: Some(role.to_string()),
        rect: Some(rect),
        path,
        style: Some(style),
    })
}

fn stroke_style(color: &str, width: f64) -> Style {
    let mut extra = serde_json::Map::new();
    extra.insert(
        "stroke_color".to_string(),
        serde_json::Value::from(color.to_string()),
    );
    extra.insert("stroke_width".to_string(), serde_json::Value::from(width));
    Style {
        extra,
        ..Style::default()
    }
}

fn fill_style(color: &str) -> Style {
    let mut extra = serde_json::Map::new();
    extra.insert(
        "fill_color".to_string(),
        serde_json::Value::from(color.to_string()),
    );
    Style {
        extra,
        ..Style::default()
    }
}

fn rect_path(rect: &Rect) -> Vec<PathCommand> {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = x0 + rect.width;
    let y1 = y0 + rect.height;
    vec![
        PathCommand {
            op: PathOp::M,
            points: Some(vec![[x0, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x1, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x1, y1]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x0, y1]]),
        },
        PathCommand {
            op: PathOp::Z,
            points: None,
        },
    ]
}

fn line_path(x: f64, y0: f64, y1: f64) -> Vec<PathCommand> {
    vec![
        PathCommand {
            op: PathOp::M,
            points: Some(vec![[x, y0]]),
        },
        PathCommand {
            op: PathOp::L,
            points: Some(vec![[x, y1]]),
        },
    ]
}

fn polygon_path(points: &[[f64; 2]]) -> Vec<PathCommand> {
    let mut commands = Vec::with_capacity(points.len() + 1);
    if let Some((first, rest)) = points.split_first() {
        commands.push(PathCommand {
            op: PathOp::M,
            points: Some(vec![*first]),
        });
        for point in rest {
            commands.push(PathCommand {
                op: PathOp::L,
                points: Some(vec![*point]),
            });
        }
        commands.push(PathCommand {
            op: PathOp::Z,
            points: None,
        });
    }
    commands
}

fn inset_rect(rect: Rect, inset: f64) -> Rect {
    Rect {
        x: rect.x + inset,
        y: rect.y + inset,
        width: rect.width - 2.0 * inset,
        height: rect.height - 2.0 * inset,
    }
}

fn rect_is_drawable(rect: &Rect) -> bool {
    [rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|value| value.is_finite())
        && rect.width > 0.0
        && rect.height > 0.0
}

fn positive(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value > 0.0)
}
