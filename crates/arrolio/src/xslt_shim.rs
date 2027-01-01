//! Metanorma extension-function shim for XSLT -> XSL-FO transforms.
//!
//! Provides the small Java/Xalan helper subset used by the non-CSA flavor
//! stylesheets (OIML/EVS/ELF/WMO/IALA) through moxml's per-transform
//! `ExtensionFunctions` registry. Functions are registered on the engine
//! document of one transform and released with it, so no state leaks across
//! renders or threads. Xalan's `xalan:nodeset` alias is normalized to EXSLT
//! `exsl:node-set` at stylesheet compile time (see [`super::xslt::normalize_stylesheet`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use moxml::extension::{Arity, ExtensionError, ExtensionFunction, ExtensionFunctions};
use regex::Regex;

fn error(message: impl Into<String>) -> ExtensionError {
    ExtensionError::new(message)
}

fn string_constructor(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args.first().cloned().unwrap_or_default())
}

fn replace_all(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let pattern = args.get(1).map(String::as_str).unwrap_or("");
    let replacement = args.get(2).map(String::as_str).unwrap_or("");
    let regex =
        Regex::new(pattern).map_err(|err| error(format!("invalid regex `{pattern}`: {err}")))?;
    Ok(regex.replace_all(input, replacement).into_owned())
}

fn matches(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let pattern = args.get(1).map(String::as_str).unwrap_or("");
    let regex =
        Regex::new(pattern).map_err(|err| error(format!("invalid regex `{pattern}`: {err}")))?;
    Ok(if regex.is_match(input) {
        "true"
    } else {
        "false"
    }
    .to_string())
}

fn upper(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args
        .first()
        .map(|value| value.to_uppercase())
        .unwrap_or_default())
}

fn lower(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args
        .first()
        .map(|value| value.to_lowercase())
        .unwrap_or_default())
}

fn trim(args: &[String]) -> Result<String, ExtensionError> {
    Ok(args
        .first()
        .map(|value| value.trim().to_string())
        .unwrap_or_default())
}

fn ends_with(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let suffix = args.get(1).map(String::as_str).unwrap_or("");
    Ok(if input.ends_with(suffix) {
        "true"
    } else {
        "false"
    }
    .to_string())
}

fn starts_with(args: &[String]) -> Result<String, ExtensionError> {
    let input = args.first().map(String::as_str).unwrap_or("");
    let prefix = args.get(1).map(String::as_str).unwrap_or("");
    Ok(if input.starts_with(prefix) {
        "true"
    } else {
        "false"
    }
    .to_string())
}

fn variables_get(
    state: &Arc<Mutex<BTreeMap<String, String>>>,
    args: &[String],
) -> Result<String, ExtensionError> {
    let key = args.first().map(String::as_str).unwrap_or("");
    let guard = state
        .lock()
        .map_err(|_| error("Variables state lock poisoned"))?;
    let value = guard.get(key).cloned().unwrap_or_default();
    if key == "num" && value.is_empty() {
        Ok("1".to_string())
    } else {
        Ok(value)
    }
}

fn variables_set(
    state: &Arc<Mutex<BTreeMap<String, String>>>,
    args: &[String],
) -> Result<String, ExtensionError> {
    let key = args.first().map(String::as_str).unwrap_or("");
    let value = args.get(1).map(String::as_str).unwrap_or("");
    let mut guard = state
        .lock()
        .map_err(|_| error("Variables state lock poisoned"))?;
    guard.insert(key.to_string(), value.to_string());
    Ok(String::new())
}

/// Builds the per-transform Metanorma/Xalan Java helper function registry.
/// The registry is created for one transform and dropped with its options;
/// the Variables map inside is therefore per-render state and cannot leak
/// between documents or threads.
pub fn extension_functions() -> ExtensionFunctions {
    let variables: Arc<Mutex<BTreeMap<String, String>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let get_state = Arc::clone(&variables);
    let set_state = Arc::clone(&variables);
    ExtensionFunctions::new()
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.global.Variables.getVariable",
                move |args: &[String]| variables_get(&get_state, args),
            )
            .with_arity(Arity::exact(1)),
        )
        .with(
            ExtensionFunction::new(
                "java:org.metanorma.fop.global.Variables.setVariable",
                move |args: &[String]| variables_set(&set_state, args),
            )
            .with_arity(Arity::exact(2)),
        )
        .with(
            ExtensionFunction::new("java:java.lang.String.new", string_constructor)
                .with_arity(Arity::exact(1)),
        )
        .with(ExtensionFunction::new("java:replaceAll", replace_all).with_arity(Arity::exact(3)))
        .with(ExtensionFunction::new("java:matches", matches).with_arity(Arity::exact(2)))
        .with(ExtensionFunction::new("java:toUpperCase", upper).with_arity(Arity::exact(1)))
        .with(ExtensionFunction::new("java:toLowerCase", lower).with_arity(Arity::exact(1)))
        .with(ExtensionFunction::new("java:trim", trim).with_arity(Arity::exact(1)))
        .with(ExtensionFunction::new("java:endsWith", ends_with).with_arity(Arity::exact(2)))
        .with(ExtensionFunction::new("java:startsWith", starts_with).with_arity(Arity::exact(2)))
}
