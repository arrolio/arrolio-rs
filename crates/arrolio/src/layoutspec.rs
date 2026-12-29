//! LayoutSpec: the typed, declarative layout language.
//! XSL-FO, CSS Paged Media and IDML are front ends that compile into this model.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::common::{
    Alignment, BoxEdges, CharacterGrid, HierarchySchema, Length, Rect, Style, WritingMode,
};
use crate::envelope::{SchemaEnvelope, LAYOUTSPEC_SCHEMA};
use crate::error::ModelError;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutSpec {
    pub schema: String,
    pub schema_version: String,
    pub page_masters: BTreeMap<String, PageMaster>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<BTreeMap<String, Style>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<Rule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streams: Option<Vec<StreamSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation_lanes: Option<BTreeMap<String, LaneSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<Generated>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<Layer>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy: Option<HierarchySchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication: Option<PublicationSpec>,
}

impl LayoutSpec {
    /// Validate `schema`/`schema_version` against the layoutspec schema id
    /// and the supported version range.
    pub fn validate_envelope(&self) -> crate::error::Result<()> {
        <Self as SchemaEnvelope>::validate_envelope(self)
    }
}

impl SchemaEnvelope for LayoutSpec {
    const EXPECTED_SCHEMA: &'static str = LAYOUTSPEC_SCHEMA;

    fn schema(&self) -> &str {
        &self.schema
    }

    fn schema_version(&self) -> &str {
        &self.schema_version
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageMaster {
    pub size: PageSize,
    pub margins: Margins,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bleed: Option<Margins>,
    pub regions: BTreeMap<String, RegionSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Columns>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_grid: Option<CharacterGrid>,
    /// Classical Chinese book page furniture (古籍版式): frame, column
    /// rules, leaf center with fish-tail marks, running head and colophon.
    /// Absent means the page emits no classical furniture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub furniture: Option<ClassicalFurniture>,
}

/// Classical Chinese book page furniture (古籍版式). Every piece is
/// optional; an absent field is off. All geometry resolves in PSM canonical
/// space (points, top-left origin, `y` down) from the body region rectangle.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ClassicalFurniture {
    /// Writing mode the furniture defaults resolve for (column-rule
    /// derivation and the colophon corner). When absent the engine uses the
    /// layout's inferred writing mode, then `lr_tb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing_mode: Option<WritingMode>,
    /// 版框 — the rule frame enclosing the body/column area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<FrameSpec>,
    /// 界行 — rule lines between text columns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_rules: Option<ColumnRulesSpec>,
    /// 魚尾 — fish-tail marks in the leaf-center strip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fish_tail: Option<FishTailSpec>,
    /// 版心 — the leaf-center vertical strip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_center: Option<LeafCenterSpec>,
    /// 書眉 — running head above the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_head: Option<RunningHeadSpec>,
    /// 牌記 — colophon box inside the frame corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colophon: Option<ColophonSpec>,
}

/// 版框 — the rectangular border around the body area.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FrameSpec {
    /// Distance in layout lengths by which the frame rectangle expands
    /// outward from the body region (default 0: flush with the body).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset: Option<Length>,
    /// Border stroke width in points (default 1.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f64>,
    /// Double border (雙邊): draw a second rectangle inside the outer one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double: Option<bool>,
    /// Gap in points between the outer and inner border when `double` is
    /// set (default 2.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// Stroke colour (default `#000000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// 界行 — vertical rule lines between text columns.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ColumnRulesSpec {
    /// Whether the rules are drawn (default `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Number of text columns the rules divide: `n` columns yield `n - 1`
    /// rule lines. When absent the count resolves from
    /// [`Columns::count`], then for vertical writing from the character
    /// grid (`floor(area width / line_pitch)`), then 1 (no rules).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Rule stroke width in points (default 0.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Distance in layout lengths inset from the frame/body edges
    /// (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset: Option<Length>,
    /// Rule colour (default `#000000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Where the 魚尾 fish-tail marks sit vertically inside the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FishTailPosition {
    /// Near the top of the frame.
    Top,
    /// Near the bottom of the frame.
    Bottom,
    /// Both top and bottom (the classical double fish tail).
    #[default]
    Both,
}

/// 魚尾 — the fish-tail mark printed in the 版心 leaf-center strip.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FishTailSpec {
    /// Where the tails sit (default `both`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<FishTailPosition>,
    /// Height of one tail mark in points (default 12.0). Its width spans
    /// the leaf-center strip when one is configured, otherwise it equals
    /// this size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Filled black tail (default `true`) or an outlined white tail
    /// (白魚尾).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filled: Option<bool>,
}

/// Which side of the frame/body area the 版心 leaf-center strip sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeafCenterSide {
    /// The start (left) edge.
    Start,
    /// The end (right) edge.
    End,
    /// Centered horizontally.
    Center,
}

/// 版心 — the narrow vertical leaf-center strip.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LeafCenterSpec {
    /// Strip width in points (default 8% of the frame width).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Which side of the frame the strip sits on (default `center`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<LeafCenterSide>,
    /// Optional text printed in the strip (volume/title/page label).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Font size for `text` in points (default 9.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
}

/// 書眉 — running head printed above the frame.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunningHeadSpec {
    /// Template text; `{title}`, `{volume}` and `{page}` are substituted
    /// with the document title, [`RunningHeadSpec::volume`] and the page
    /// number.
    pub text: String,
    /// Value substituted for `{volume}` (empty when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    /// Font size in points (default 9.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Horizontal alignment inside the frame width (default `center`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Alignment>,
}

/// Corner of the frame the 牌記 colophon box is placed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColophonCorner {
    /// Lower-left corner.
    BottomLeft,
    /// Lower-right corner.
    BottomRight,
    /// Upper-left corner.
    TopLeft,
    /// Upper-right corner.
    TopRight,
}

/// 牌記 — the colophon box inside the frame corner.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ColophonSpec {
    /// Corner of the frame the colophon box sits in. Defaults to
    /// bottom-left for vertical writing and bottom-right for horizontal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner: Option<ColophonCorner>,
    /// Explicit colophon box in PSM canonical page coordinates (points,
    /// top-left origin). Overrides `corner`; its width controls text
    /// wrapping and its height sizes the border box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    /// Colophon inscription text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Font size in points (default 9.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PageSize {
    Named(PageSizeName),
    Custom(crate::common::Size),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageSizeName {
    #[serde(rename = "A3")]
    A3,
    #[serde(rename = "A4")]
    A4,
    #[serde(rename = "A5")]
    A5,
    #[serde(rename = "A6")]
    A6,
    #[serde(rename = "letter")]
    Letter,
    #[serde(rename = "legal")]
    Legal,
    #[serde(rename = "tabloid")]
    Tabloid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Margins {
    Single(Length),
    Edges(BoxEdges),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegionSide {
    Before,
    After,
    Start,
    End,
    Body,
    Footnote,
    Annotation,
    Header,
    Footer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<RegionSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<Alignment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Columns {
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<ColumnRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

/// Rule selector: `name (":" page-pseudo)* ("," name ...)*`.
/// Page pseudo-classes: `first`, `left`, `right`, `nth(<integer>)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    pub items: Vec<SelectorItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorItem {
    pub name: String,
    pub pseudos: Vec<PagePseudo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PagePseudo {
    First,
    Left,
    Right,
    Blank,
    Nth(u32),
}

impl FromStr for Selector {
    type Err = ModelError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        parse_selector(input)
    }
}

impl fmt::Display for PagePseudo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PagePseudo::First => f.write_str("first"),
            PagePseudo::Left => f.write_str("left"),
            PagePseudo::Right => f.write_str("right"),
            PagePseudo::Blank => f.write_str("blank"),
            PagePseudo::Nth(n) => write!(f, "nth({n})"),
        }
    }
}

impl fmt::Display for SelectorItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        for pseudo in &self.pseudos {
            write!(f, ":{pseudo}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self.items.iter().map(ToString::to_string).collect();
        f.write_str(&parts.join(","))
    }
}

impl Serialize for Selector {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Selector {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

fn parse_selector(input: &str) -> Result<Selector, ModelError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Err(ModelError::InvalidSelector("empty selector".to_string()));
    }
    let mut index = 0;
    let mut items = Vec::new();
    loop {
        items.push(parse_selector_item(input, &mut index)?);
        if index == bytes.len() {
            break;
        }
        if bytes[index] != b',' {
            return Err(ModelError::InvalidSelector(input.to_string()));
        }
        index += 1;
        while index < bytes.len() && (bytes[index] == b' ' || bytes[index] == b'\t') {
            index += 1;
        }
        if index == bytes.len() {
            return Err(ModelError::InvalidSelector(input.to_string()));
        }
    }
    Ok(Selector { items })
}

fn parse_selector_item(input: &str, index: &mut usize) -> Result<SelectorItem, ModelError> {
    let bytes = input.as_bytes();
    let start = *index;
    if *index >= bytes.len() || !bytes[*index].is_ascii_alphabetic() {
        return Err(ModelError::InvalidSelector(input.to_string()));
    }
    *index += 1;
    while *index < bytes.len()
        && (bytes[*index].is_ascii_alphanumeric() || bytes[*index] == b'_' || bytes[*index] == b'-')
    {
        *index += 1;
    }
    let name = input[start..*index].to_string();
    let mut pseudos = Vec::new();
    while *index < bytes.len() && bytes[*index] == b':' {
        *index += 1;
        let pseudo_start = *index;
        while *index < bytes.len()
            && (bytes[*index].is_ascii_alphanumeric()
                || bytes[*index] == b'('
                || bytes[*index] == b')'
                || bytes[*index] == b'_'
                || bytes[*index] == b'-')
        {
            *index += 1;
        }
        let pseudo = &input[pseudo_start..*index];
        let parsed = match pseudo {
            "first" => PagePseudo::First,
            "left" => PagePseudo::Left,
            "right" => PagePseudo::Right,
            "blank" => PagePseudo::Blank,
            other => match other
                .strip_prefix("nth(")
                .and_then(|rest| rest.strip_suffix(')'))
            {
                Some(inner) if !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) => {
                    let n = inner
                        .parse::<u32>()
                        .map_err(|_| ModelError::InvalidSelector(input.to_string()))?;
                    PagePseudo::Nth(n)
                }
                _ => return Err(ModelError::InvalidSelector(input.to_string())),
            },
        };
        pseudos.push(parsed);
    }
    Ok(SelectorItem { name, pseudos })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub selector: Selector,
    pub style: Style,
}

/// Stream flow vocabulary: `body | footnote | float | annotation | running:<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flow {
    Body,
    Footnote,
    Float,
    Annotation,
    Running(String),
}

impl fmt::Display for Flow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Flow::Body => f.write_str("body"),
            Flow::Footnote => f.write_str("footnote"),
            Flow::Float => f.write_str("float"),
            Flow::Annotation => f.write_str("annotation"),
            Flow::Running(name) => write!(f, "running:{name}"),
        }
    }
}

impl FromStr for Flow {
    type Err = ModelError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input {
            "body" => Ok(Flow::Body),
            "footnote" => Ok(Flow::Footnote),
            "float" => Ok(Flow::Float),
            "annotation" => Ok(Flow::Annotation),
            other => other
                .strip_prefix("running:")
                .filter(|name| is_running_name(name))
                .map(|name| Flow::Running(name.to_string()))
                .ok_or_else(|| ModelError::InvalidFlow(input.to_string())),
        }
    }
}

fn is_running_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b) if b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

impl Serialize for Flow {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Flow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StreamTarget {
    Name(String),
    Chain(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamSpec {
    pub flow: Flow,
    pub target: StreamTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    Over,
    Under,
    InlineAfter,
    Margin,
    Marks,
    Interlinear,
    Marker,
    #[serde(rename = "side-line")]
    SideLine,
    Annotation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaneOrientation {
    Upright,
    Rotated,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Collision {
    Stack,
    Shift,
    Overlap,
    Drop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaneSpec {
    pub lane: LaneKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Length>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<LaneOrientation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collision: Option<Collision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_break: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Generated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counters: Option<Vec<CounterSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string_set: Option<Vec<StringSetSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<TargetSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmarks: Option<Vec<BookmarkSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<serde_json::Map<String, Value>>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CounterSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StringSetSpec {
    pub name: String,
    pub selector: Selector,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TargetSpec {
    pub name: String,
    pub selector: Selector,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkSpec {
    pub selector: Selector,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Vec<String>>,
}

/// One configured content-type taxonomy entry. A bare name declares a type
/// with default metadata; the detailed form adds label, required-field, TOC,
/// alias and page-template metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ContentTypeSpec {
    /// A bare content-type kind name.
    Name(String),
    /// A content-type kind with optional metadata overrides.
    Detailed {
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requires_title: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requires_byline: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        toc: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aliases: Option<Vec<String>>,
        /// Page-template name selected for this type (`template` is accepted
        /// as an alias on input).
        #[serde(default, skip_serializing_if = "Option::is_none", alias = "template")]
        page_template: Option<String>,
        /// Default body column count for articles of this type.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<u32>,
        /// Article elements that span all columns for this type.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spans: Option<Vec<String>>,
        #[serde(flatten, default)]
        extra: serde_json::Map<String, Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublicationSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_types: Option<Vec<ContentTypeSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub templates: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toc: Option<serde_json::Map<String, Value>>,
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}
