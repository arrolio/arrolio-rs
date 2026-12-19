//! Flowables (text, heading, image, spacer, page break, footnote marker)
//! and block-margin collapse, mirroring Ruby
//! `Arrolio::Flowables::*` and `Engine::MarginCollapse`.

use crate::common::{Alignment, Rect};
use crate::fontmetrics::GlyphMeasurer;
use crate::layoutspec::LayoutSpec;
use crate::textlayout::knuth_plass::knuth_plass_layout;
use crate::textlayout::{greedy_layout, Line, ParagraphRun};

pub const MATH_LINE_FACTOR: f64 = 1.9;

/// Points per millimetre (Ruby `FootnoteMarkerFlowable::MM_TO_PT`).
pub const MM_TO_PT: f64 = 2.83464567;
/// Gap between the footnote zone and the footnote block
/// (Ruby `FootnoteMarkerFlowable::ZONE_GAP`).
pub const ZONE_GAP: f64 = 20.0;

const DEFAULT_FOOTNOTE_FONT_SIZE: f64 = 9.0;
const DEFAULT_FOOTNOTE_MARGIN_BOTTOM_MM: f64 = 26.5;

/// Paragraph line-breaking strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineBreak {
    /// First-fit greedy breaking (Ruby `TextLayout::Greedy`).
    #[default]
    Greedy,
    /// Optimal Knuth-Plass breaking (`TextLayout::KnuthPlass`).
    KnuthPlass,
}

/// Overlap subtracted from the incoming flowable's consumption:
/// `min(previous space_after, current space_before)`.
pub fn margin_overlap(previous_space_after: f64, current_space_before: f64) -> f64 {
    previous_space_after.min(current_space_before)
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub font_name: String,
    pub font_size: f64,
    pub line_spacing: f64,
    pub align: Alignment,
    pub margin_top: f64,
    pub margin_bottom: f64,
    pub widows: u32,
    pub line_break: LineBreak,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_name: "Helvetica".to_string(),
            font_size: 12.0,
            line_spacing: 1.2,
            align: Alignment::Left,
            margin_top: 0.0,
            margin_bottom: 0.0,
            widows: 1,
            line_break: LineBreak::Greedy,
        }
    }
}

/// A laid-out paragraph box in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedTextBlock {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub lines: Vec<Line>,
    pub line_height: f64,
    pub hanging_indent: f64,
    pub line_heights: Vec<f64>,
    pub anchor_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TextFlowable {
    pub runs: Vec<ParagraphRun>,
    pub style: TextStyle,
    pub hanging_indent: f64,
    pub anchor_id: Option<String>,
    measurer: GlyphMeasurer,
}

impl TextFlowable {
    pub fn new(runs: Vec<ParagraphRun>, style: TextStyle) -> Self {
        let measurer = GlyphMeasurer::new(&style.font_name);
        Self {
            runs,
            style,
            hanging_indent: 0.0,
            anchor_id: None,
            measurer,
        }
    }

    pub fn with_measurer(mut self, measurer: GlyphMeasurer) -> Self {
        self.measurer = measurer;
        self
    }

    pub fn with_hanging_indent(mut self, hanging_indent: f64) -> Self {
        self.hanging_indent = hanging_indent;
        self
    }

    pub fn with_anchor_id(mut self, anchor_id: impl Into<String>) -> Self {
        self.anchor_id = Some(anchor_id.into());
        self
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn line_height(&self) -> f64 {
        self.measurer
            .line_height(self.style.font_size, self.style.line_spacing)
    }

    pub fn laid_out(&self, width: f64) -> Vec<Line> {
        let effective_width = width - self.hanging_indent;
        match self.style.line_break {
            LineBreak::KnuthPlass => knuth_plass_layout(
                &self.runs,
                &self.measurer,
                effective_width,
                self.style.align,
            ),
            LineBreak::Greedy => greedy_layout(
                &self.runs,
                &self.measurer,
                effective_width,
                self.style.align,
            ),
        }
    }

    fn text_height(&self, lines: &[Line]) -> f64 {
        let line_height = self.line_height();
        let math_lines = lines.iter().filter(|line| is_math_line(line)).count() as f64;
        lines.len() as f64 * line_height + math_lines * line_height * (MATH_LINE_FACTOR - 1.0)
    }

    pub fn height(&self, width: f64) -> f64 {
        let lines = self.laid_out(width);
        self.text_height(&lines) + self.space_before() + self.space_after()
    }

    /// Emits the paragraph box and its consumed height.
    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Option<PlacedTextBlock>, f64) {
        let lines = self.laid_out(width);
        let line_height = self.line_height();
        let text_height = self.text_height(&lines);
        let total = text_height + self.space_before() + self.space_after();
        if lines.is_empty() {
            return (None, total);
        }
        let text_y = y - self.space_before();
        let line_heights = lines
            .iter()
            .map(|line| {
                if is_math_line(line) {
                    line_height * MATH_LINE_FACTOR
                } else {
                    line_height
                }
            })
            .collect();
        let block = PlacedTextBlock {
            x,
            y: text_y - text_height,
            width,
            height: text_height,
            lines,
            line_height,
            hanging_indent: self.hanging_indent,
            line_heights,
            anchor_id: self.anchor_id.clone(),
        };
        (Some(block), total)
    }

    pub fn min_keep_height(&self, _width: f64) -> f64 {
        self.space_before() + self.style.widows.max(1) as f64 * self.line_height()
    }

    pub fn split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<TextFlowable>, Option<TextFlowable>) {
        let natural = self.height(width);
        if natural <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(
        &self,
        width: f64,
        remaining_height: f64,
    ) -> (Option<TextFlowable>, Option<TextFlowable>) {
        let lines = self.laid_out(width);
        let line_h = self.line_height();
        let available = remaining_height - self.space_before();
        let mut head_count = (available / line_h).floor() as isize;
        head_count = head_count.min(lines.len() as isize);
        if head_count < 1 && !lines.is_empty() {
            head_count = 1;
        }
        let head_count = head_count.max(0) as usize;
        let head_lines = &lines[..head_count];
        let tail_lines = &lines[head_count..];
        let head_runs = collect_runs(head_lines);
        let tail_runs = collect_runs(tail_lines);
        let head = build_flowable(head_runs, self);
        let tail = build_flowable(tail_runs, self);
        (head, tail)
    }
}

fn build_flowable(runs: Vec<ParagraphRun>, source: &TextFlowable) -> Option<TextFlowable> {
    if runs.is_empty() {
        return None;
    }
    let mut flowable =
        TextFlowable::new(runs, source.style.clone()).with_measurer(source.measurer.clone());
    flowable.hanging_indent = 0.0;
    Some(flowable)
}

fn collect_runs(lines: &[Line]) -> Vec<ParagraphRun> {
    let mut runs: Vec<ParagraphRun> = Vec::new();
    for line in lines {
        let first = line.placed_runs.first().map(|placed| placed.run.clone());
        if separator_needed(runs.last(), first.as_ref()) {
            if let Some(first_run) = &first {
                let mut separator = first_run.clone();
                separator.text = " ".to_string();
                runs.push(separator);
            }
        }
        for placed in &line.placed_runs {
            runs.push(placed.run.clone());
        }
    }
    runs
}

fn separator_needed(last_run: Option<&ParagraphRun>, first_run: Option<&ParagraphRun>) -> bool {
    let (Some(last), Some(first)) = (last_run, first_run) else {
        return false;
    };
    if last.text.ends_with('-') {
        return false;
    }
    if last.text.chars().last().is_some_and(char::is_whitespace)
        || first.text.chars().next().is_some_and(char::is_whitespace)
    {
        return false;
    }
    true
}

fn is_math_line(line: &Line) -> bool {
    line.placed_runs
        .iter()
        .any(|placed| contains_math_operator(&placed.run.text))
}

fn contains_math_operator(text: &str) -> bool {
    const OPERATORS: [char; 6] = [
        '\u{2264}', '\u{2265}', '\u{d7}', '\u{f7}', '\u{b1}', '\u{2212}',
    ];
    if text
        .chars()
        .any(|character| OPERATORS.contains(&character) || character == '\u{2260}')
    {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(2)
        .any(|pair| pair[0] == '+' && pair[1].is_ascii_digit())
}

/// A box emitted by a flowable, in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum PlacedBox {
    Text(PlacedTextBlock),
    Image(PlacedImage),
}

/// A placed image box in PDF-style (bottom-left) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedImage {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub src: String,
    pub alt: Option<String>,
}

/// Vertical space (`Flowables::Spacer`): splittable across pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Spacer {
    pub amount: f64,
}

impl Spacer {
    pub fn new(amount: f64) -> Self {
        Self { amount }
    }

    pub fn height(&self, _width: f64) -> f64 {
        self.amount
    }

    pub fn emit(&self, _x: f64, _y: f64, _width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), self.amount)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn space_before(&self) -> f64 {
        0.0
    }

    pub fn space_after(&self) -> f64 {
        0.0
    }

    pub fn split(&self, width: f64, remaining_height: f64) -> (Option<Spacer>, Option<Spacer>) {
        if self.amount <= remaining_height {
            (Some(self.clone()), None)
        } else {
            self.do_split(width, remaining_height)
        }
    }

    pub fn do_split(&self, _width: f64, remaining_height: f64) -> (Option<Spacer>, Option<Spacer>) {
        if self.amount <= remaining_height {
            (Some(self.clone()), None)
        } else {
            let head = remaining_height.max(0.0);
            (
                Some(Spacer::new(head)),
                Some(Spacer::new(self.amount - head)),
            )
        }
    }
}

/// A zero-height flowable that forces the next content onto a new page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageBreak;

impl PageBreak {
    pub fn new() -> Self {
        Self
    }

    pub fn height(&self, _width: f64) -> f64 {
        0.0
    }

    pub fn emit(&self, _x: f64, _y: f64, _width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), 0.0)
    }

    pub fn page_break_after(&self) -> bool {
        true
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        0.0
    }

    pub fn space_after(&self) -> f64 {
        0.0
    }
}

/// A section heading: optional number + title text, anchored by `id`.
/// Mirrors Ruby `Flowables::HeadingFlowable < TextFlowable`.
#[derive(Debug, Clone)]
pub struct HeadingFlowable {
    pub level: u32,
    pub number: Option<String>,
    pub title: String,
    pub id: Option<String>,
    style: TextStyle,
    text: TextFlowable,
}

impl HeadingFlowable {
    pub fn new(title: impl Into<String>, style: TextStyle) -> Self {
        let mut heading = Self {
            level: 1,
            number: None,
            title: title.into(),
            id: None,
            text: TextFlowable::new(Vec::new(), style.clone()),
            style,
        };
        heading.rebuild();
        heading
    }

    pub fn with_level(mut self, level: u32) -> Self {
        self.level = level;
        self
    }

    pub fn with_number(mut self, number: impl Into<String>) -> Self {
        self.number = Some(number.into());
        self.rebuild();
        self
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self.rebuild();
        self
    }

    fn rebuild(&mut self) {
        let mut text = TextFlowable::new(
            vec![ParagraphRun::plain(self.full_text(), self.style.font_size)],
            self.style.clone(),
        );
        if let Some(id) = &self.id {
            text = text.with_anchor_id(id.clone());
        }
        self.text = text;
    }

    /// The heading text: `"number title"` when numbered, otherwise `title`.
    pub fn full_text(&self) -> String {
        match &self.number {
            Some(number) => format!("{number} {}", self.title),
            None => self.title.clone(),
        }
    }

    pub fn text(&self) -> &TextFlowable {
        &self.text
    }

    pub fn style(&self) -> &TextStyle {
        &self.style
    }

    pub fn height(&self, width: f64) -> f64 {
        self.text.height(width)
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Option<PlacedTextBlock>, f64) {
        self.text.emit(x, y, width)
    }

    pub fn splittable(&self) -> bool {
        true
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// Scales an image to `display_width`, or to the available width when
/// `display_width` is unset or wider, preserving the aspect ratio.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageFlowable {
    pub src: String,
    pub natural_width: f64,
    pub natural_height: f64,
    pub display_width: Option<f64>,
    pub alt: Option<String>,
}

impl ImageFlowable {
    pub fn new(src: impl Into<String>, natural_width: f64, natural_height: f64) -> Self {
        Self {
            src: src.into(),
            natural_width,
            natural_height,
            display_width: None,
            alt: None,
        }
    }

    pub fn with_display_width(mut self, display_width: f64) -> Self {
        self.display_width = Some(display_width);
        self
    }

    pub fn with_alt(mut self, alt: impl Into<String>) -> Self {
        self.alt = Some(alt.into());
        self
    }

    pub fn actual_width(&self, width: f64) -> f64 {
        match self.display_width {
            Some(display_width) if display_width < width => display_width,
            _ => width,
        }
    }

    pub fn height(&self, width: f64) -> f64 {
        if self.natural_width == 0.0 {
            return 0.0;
        }
        let actual_w = self.actual_width(width);
        actual_w * (self.natural_height / self.natural_width)
    }

    pub fn emit(&self, x: f64, y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        if self.natural_width == 0.0 {
            return (Vec::new(), 0.0);
        }
        let actual_w = self.actual_width(width);
        let actual_h = actual_w * (self.natural_height / self.natural_width);
        let placed = PlacedImage {
            x,
            y: y - actual_h,
            width: actual_w,
            height: actual_h,
            src: self.src.clone(),
            alt: self.alt.clone(),
        };
        (vec![PlacedBox::Image(placed)], actual_h)
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        0.0
    }

    pub fn space_after(&self) -> f64 {
        0.0
    }
}

/// Content of a footnote: its marker, paragraph body text and optional id.
#[derive(Debug, Clone, PartialEq)]
pub struct Footnote {
    pub marker: String,
    pub body: Vec<String>,
    pub id: Option<String>,
}

impl Footnote {
    pub fn new(marker: impl Into<String>, body: Vec<String>) -> Self {
        Self {
            marker: marker.into(),
            body,
            id: None,
        }
    }

    pub fn from_text(marker: impl Into<String>, body: impl Into<String>) -> Self {
        Self::new(marker, vec![body.into()])
    }

    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Body paragraphs joined with a single space (Ruby `body_text`).
    pub fn body_text(&self) -> String {
        self.body.join(" ")
    }
}

/// A laid-out footnote block: the footnote and its emitted text boxes
/// (PDF bottom-left coordinates).
#[derive(Debug, Clone, PartialEq)]
pub struct FootnoteBlock {
    pub footnote: Footnote,
    pub boxes: Vec<PlacedTextBlock>,
}

/// Page-level inputs to the shared footnote layout policy
/// (Ruby `page.footnotes` / `page.body_region` / `page.width`).
#[derive(Debug, Clone)]
pub struct FootnotePage {
    pub footnotes: Vec<Footnote>,
    pub body: Option<Rect>,
    pub page_width: f64,
}

/// Anchors a footnote to the page it is referenced on and reserves the
/// vertical space its body needs at the page bottom.
#[derive(Debug, Clone)]
pub struct FootnoteMarkerFlowable {
    pub footnote: Footnote,
    pub style: TextStyle,
}

impl FootnoteMarkerFlowable {
    pub const MM_TO_PT: f64 = crate::flowables::MM_TO_PT;
    pub const ZONE_GAP: f64 = crate::flowables::ZONE_GAP;

    pub fn new(footnote: Footnote) -> Self {
        Self {
            footnote,
            style: TextStyle {
                font_size: DEFAULT_FOOTNOTE_FONT_SIZE,
                ..TextStyle::default()
            },
        }
    }

    pub fn with_style(mut self, style: TextStyle) -> Self {
        self.style = style;
        self
    }

    /// The footnote as it renders at the page bottom: marker + ")" prefix,
    /// body paragraphs joined, footnote style and a 2pt gap after.
    pub fn body_flowable(footnote: &Footnote, style: &TextStyle) -> TextFlowable {
        let footnote_style = TextStyle {
            margin_top: 0.0,
            margin_bottom: 2.0,
            ..style.clone()
        };
        let mut runs = vec![ParagraphRun::plain(
            format!("{}) ", footnote.marker),
            footnote_style.font_size,
        )];
        for paragraph in &footnote.body {
            runs.push(ParagraphRun::plain(
                paragraph.clone(),
                footnote_style.font_size,
            ));
        }
        TextFlowable::new(runs, footnote_style)
    }

    /// Resolves the `footnote` style from the layout spec, falling back to
    /// the default footnote style (9pt).
    pub fn footnote_style(layout_spec: Option<&LayoutSpec>) -> TextStyle {
        let mut style = TextStyle {
            font_size: DEFAULT_FOOTNOTE_FONT_SIZE,
            ..TextStyle::default()
        };
        let Some(definition) = layout_spec
            .and_then(|spec| spec.styles.as_ref())
            .and_then(|styles| styles.get("footnote"))
        else {
            return style;
        };
        if let Some(font) = &definition.font {
            style.font_name = font.clone();
        }
        if let Some(size) = definition
            .size
            .as_ref()
            .and_then(crate::geometry::length_to_pt)
        {
            style.font_size = size;
        }
        if let Some(align) = definition.align {
            style.align = align;
        }
        style
    }

    /// Bottom margin in points; the Rust `LayoutSpec` does not carry a
    /// header/footer block yet, so this is Ruby's default 26.5mm.
    pub fn margin_bottom(_layout_spec: Option<&LayoutSpec>) -> f64 {
        DEFAULT_FOOTNOTE_MARGIN_BOTTOM_MM * MM_TO_PT
    }

    /// Lays out the page's footnote bodies as boxes in PDF (bottom-left)
    /// coordinates. The renderer and the PSM emitter share this single
    /// policy so the drawn block and the layout model agree.
    pub fn laid_out(page: &FootnotePage, layout_spec: Option<&LayoutSpec>) -> Vec<FootnoteBlock> {
        if page.footnotes.is_empty() {
            return Vec::new();
        }
        let style = Self::footnote_style(layout_spec);
        let (x, width) = match &page.body {
            Some(body) => (body.x, body.width),
            None => (page.page_width * 0.075, page.page_width * 0.85),
        };
        let flowables: Vec<TextFlowable> = page
            .footnotes
            .iter()
            .map(|footnote| Self::body_flowable(footnote, &style))
            .collect();
        let total: f64 = flowables.iter().map(|flow| flow.height(width)).sum();
        let mut y = Self::margin_bottom(layout_spec) + ZONE_GAP + total;
        page.footnotes
            .iter()
            .zip(flowables.iter())
            .map(|(footnote, flow)| {
                let (block, _) = flow.emit(x, y, width);
                y -= flow.height(width);
                FootnoteBlock {
                    footnote: footnote.clone(),
                    boxes: block.into_iter().collect(),
                }
            })
            .collect()
    }

    pub fn height(&self, width: f64) -> f64 {
        Self::body_flowable(&self.footnote, &self.style).height(width)
    }

    /// Emits nothing into the body area: the consumed height frees the
    /// bottom zone where the footnote body is drawn.
    pub fn emit(&self, _x: f64, _y: f64, width: f64) -> (Vec<PlacedBox>, f64) {
        (Vec::new(), self.height(width))
    }

    pub fn splittable(&self) -> bool {
        false
    }

    pub fn space_before(&self) -> f64 {
        self.style.margin_top
    }

    pub fn space_after(&self) -> f64 {
        self.style.margin_bottom
    }
}

/// A heterogeneous flowable for the mixed-flowable paged engine.
#[derive(Debug, Clone)]
pub enum Flowable {
    Text(TextFlowable),
    Heading(HeadingFlowable),
    Image(ImageFlowable),
    Spacer(Spacer),
    PageBreak(PageBreak),
    FootnoteMarker(FootnoteMarkerFlowable),
}

impl Flowable {
    pub fn height(&self, width: f64) -> f64 {
        match self {
            Flowable::Text(flowable) => flowable.height(width),
            Flowable::Heading(heading) => heading.height(width),
            Flowable::Image(image) => image.height(width),
            Flowable::Spacer(spacer) => spacer.height(width),
            Flowable::PageBreak(_) => 0.0,
            Flowable::FootnoteMarker(marker) => marker.height(width),
        }
    }

    pub fn space_before(&self) -> f64 {
        match self {
            Flowable::Text(flowable) => flowable.space_before(),
            Flowable::Heading(heading) => heading.space_before(),
            Flowable::Image(image) => image.space_before(),
            Flowable::Spacer(spacer) => spacer.space_before(),
            Flowable::PageBreak(_) => 0.0,
            Flowable::FootnoteMarker(marker) => marker.space_before(),
        }
    }

    pub fn space_after(&self) -> f64 {
        match self {
            Flowable::Text(flowable) => flowable.space_after(),
            Flowable::Heading(heading) => heading.space_after(),
            Flowable::Image(image) => image.space_after(),
            Flowable::Spacer(spacer) => spacer.space_after(),
            Flowable::PageBreak(_) => 0.0,
            Flowable::FootnoteMarker(marker) => marker.space_after(),
        }
    }

    pub fn page_break_after(&self) -> bool {
        matches!(self, Flowable::PageBreak(_))
    }

    pub fn splittable(&self) -> bool {
        match self {
            Flowable::Text(flowable) => flowable.splittable(),
            Flowable::Heading(_) => true,
            Flowable::Image(image) => image.splittable(),
            Flowable::Spacer(spacer) => spacer.splittable(),
            Flowable::PageBreak(page_break) => page_break.splittable(),
            Flowable::FootnoteMarker(marker) => marker.splittable(),
        }
    }

    pub fn split(&self, width: f64, remaining_height: f64) -> (Option<Flowable>, Option<Flowable>) {
        match self {
            Flowable::Text(flowable) => {
                let (head, tail) = flowable.split(width, remaining_height);
                (head.map(Flowable::Text), tail.map(Flowable::Text))
            }
            Flowable::Heading(heading) => {
                let (head, tail) = heading.text().split(width, remaining_height);
                (head.map(Flowable::Text), tail.map(Flowable::Text))
            }
            Flowable::Spacer(spacer) => {
                let (head, tail) = spacer.split(width, remaining_height);
                (head.map(Flowable::Spacer), tail.map(Flowable::Spacer))
            }
            Flowable::Image(_) | Flowable::PageBreak(_) | Flowable::FootnoteMarker(_) => {
                (Some(self.clone()), None)
            }
        }
    }
}

impl From<TextFlowable> for Flowable {
    fn from(flowable: TextFlowable) -> Self {
        Flowable::Text(flowable)
    }
}

impl From<HeadingFlowable> for Flowable {
    fn from(flowable: HeadingFlowable) -> Self {
        Flowable::Heading(flowable)
    }
}

impl From<ImageFlowable> for Flowable {
    fn from(flowable: ImageFlowable) -> Self {
        Flowable::Image(flowable)
    }
}

impl From<Spacer> for Flowable {
    fn from(flowable: Spacer) -> Self {
        Flowable::Spacer(flowable)
    }
}

impl From<PageBreak> for Flowable {
    fn from(flowable: PageBreak) -> Self {
        Flowable::PageBreak(flowable)
    }
}

impl From<FootnoteMarkerFlowable> for Flowable {
    fn from(flowable: FootnoteMarkerFlowable) -> Self {
        Flowable::FootnoteMarker(flowable)
    }
}
