//! The Arrolio model languages: human-readable textual syntaxes for the
//! LayoutSpec layout language (loom), the Paged Stream Model (PSM) and the
//! Page Presentation Stream (PPS).
//!
//! Every syntax is a lossless projection into the typed model: parsing a
//! printed document returns the same model, and printing is deterministic
//! (canonical). See the `syntax` module for the grammar and
//! `docs/language.md` for the construct vocabulary.
//!
//! ```
//! use arrolio::language::{parse_psm, print_psm};
//! use arrolio::psm::LayoutDocument;
//!
//! # fn demo(document: &LayoutDocument) {
//! let text = print_psm(document).expect("prints");
//! let parsed: LayoutDocument = parse_psm(&text).expect("parses");
//! assert_eq!(&parsed, document);
//! # }
//! ```

pub mod layoutspec;
pub mod pps;
pub mod psm;
mod syntax;

pub use layoutspec::{parse as parse_layoutspec, print as print_layoutspec};
pub use pps::{parse as parse_pps, print as print_pps};
pub use psm::{parse as parse_psm, print as print_psm};
pub use syntax::{Document, Form, Value};

use serde_json::Number;

use crate::common::{PathCommand, PathOp, Point, Rect, Size, Style};
use crate::error::{ModelError, Result};
use crate::psm::{Orientation, TextDirection};

pub(crate) fn language_error(message: impl Into<String>) -> ModelError {
    ModelError::Language {
        line: 0,
        column: 0,
        message: message.into(),
    }
}

pub(crate) fn num_f64(value: f64) -> Result<Value> {
    Number::from_f64(value)
        .map(Value::Num)
        .ok_or_else(|| language_error("non-finite number cannot be printed"))
}

pub(crate) fn num_u32(value: u32) -> Value {
    Value::Num(Number::from(value))
}

pub(crate) fn num_i64(value: i64) -> Value {
    Value::Num(Number::from(value))
}

pub(crate) fn rect_value(rect: Rect) -> Result<Value> {
    Ok(Value::Call(
        "rect".to_string(),
        vec![
            num_f64(rect.x)?,
            num_f64(rect.y)?,
            num_f64(rect.width)?,
            num_f64(rect.height)?,
        ],
    ))
}

pub(crate) fn point_value(point: &Point) -> Result<Value> {
    Ok(Value::Call(
        "point".to_string(),
        vec![num_f64(point.x)?, num_f64(point.y)?],
    ))
}

pub(crate) fn size_value(size: Size) -> Result<Value> {
    Ok(Value::Call(
        "size".to_string(),
        vec![num_f64(size.width)?, num_f64(size.height)?],
    ))
}

pub(crate) fn range_value(range: [u32; 2]) -> Value {
    Value::Call(
        "range".to_string(),
        vec![num_u32(range[0]), num_u32(range[1])],
    )
}

pub(crate) fn style_value(style: &Style) -> Result<Value> {
    let json = serde_json::to_value(style)?;
    Ok(syntax::json_to_value(&json))
}

pub(crate) fn path_command_value(command: &PathCommand) -> Result<Value> {
    let name = match command.op {
        PathOp::M => "M",
        PathOp::L => "L",
        PathOp::C => "C",
        PathOp::Q => "Q",
        PathOp::Z => "Z",
    };
    let Some(points) = &command.points else {
        return Ok(Value::Call(name.to_string(), Vec::new()));
    };
    let mut args = Vec::with_capacity(points.len() * 2);
    for pair in points {
        args.push(num_f64(pair[0])?);
        args.push(num_f64(pair[1])?);
    }
    Ok(Value::Call(name.to_string(), args))
}

pub(crate) fn text_direction_word(direction: TextDirection) -> &'static str {
    match direction {
        TextDirection::Ltr => "ltr",
        TextDirection::Rtl => "rtl",
        TextDirection::Ttb => "ttb",
    }
}

pub(crate) fn orientation_word(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::Upright => "upright",
        Orientation::Rotated => "rotated",
    }
}
