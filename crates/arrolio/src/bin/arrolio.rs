//! `arrolio` command-line interface.
//!
//! Version: the binary reports `arrolio <CARGO_PKG_VERSION>`. Every JSON
//! artifact matches the versioned Arrolio schemas (`arrolio.psm`,
//! `arrolio.pps`, `arrolio.content`, `arrolio.layoutspec`,
//! `arrolio.diagnostics`; schema version `0.1.0`), is canonical
//! (sorted-key JSON) and newline-terminated, so identical input produces
//! byte-identical output.
//!
//! Exit codes:
//! * `0` - success
//! * `1` - runtime or I/O error
//! * `2` - usage or validation error (bad arguments, invalid input data)

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use serde_json::Value;

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::diagnostics::{Diagnostic, Severity};
use arrolio::facade;
use arrolio::render_pdf::{PageRange, PdfConformance};
use arrolio::{FoOutputProfile, FoRenderOptions};

const PROGRAM: &str = "arrolio";
const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
arrolio - paged-media engine command line

Usage:
  arrolio <command> [options]
  arrolio --help
  arrolio --version

Commands:
  render       Render flavor XML input to PDF, SVG preview, HTML or EPUB
  layout       Dump the canonical Paged Stream Model (layout.json)
  pps          Lower a PSM layout.json to the PPS artifact
  diagnostics  Dump the diagnostics.json artifact
  content      Dump content.json from flavor XML input
  cham         Convert CHAM JSON to content.json
  css          Compile CSS Paged Media to layoutspec.json
  fo           Compile XSL-FO to layoutspec.json
  fo-pdf       Render XSL-FO directly to PDF (no JVM)
  xslt         Transform XML with XSLT to XSL-FO (no JVM)
  fmt          Canonicalize a PSM/PPS/LayoutSpec model-language document
  diff         Structurally diff two JSON artifacts
  validate     Validate a JSON model document envelope and model

Run `arrolio <command> --help` for command-specific usage.
";

const RENDER_HELP: &str = "\
Usage: arrolio render --flavor <dir> <input.xml> [-o out.pdf]
                      [--format pdf|svg|html|epub] [--pages <range>]
                      [--strict] [--conformance <profile>] [--metadata key=value]...

Render flavor XML input to PDF (default), SVG preview pages, fixed-layout
HTML or fixed-layout EPUB 3 (stdout unless -o is given).

With --format svg a single-page document writes one SVG document; a
multi-page document writes one file per page named `<output>.p<N>.svg`
when -o is given and concatenates the SVG documents on stdout otherwise.

Options:
  --flavor <dir>        Flavor directory (layout_spec, adapter_rules, flow_rules)
  --format <fmt>        Output format: pdf (default), svg, html or epub
  -o, --output <path>   Write the rendered output to <path> instead of stdout
  --pages <range>       Render only this page range: N, N-M, N- or -M
                        (1-based, inclusive; --format pdf or svg)
  --strict              Enable strict font registration
  --conformance <p>     PDF conformance profile: pdfa4, pdfa4f, pdfa4e, pdfua2
                        (--format pdf only)
  --metadata key=value  Document metadata override (repeatable)
  -h, --help            Show this help
";

const LAYOUT_HELP: &str = "\
Usage: arrolio layout --flavor <dir> <input.xml> [-o layout.json]
                      [--diagnostics diag.json] [--pps pps.json]
                      [--strict] [--metadata key=value]...

Run the flavor pipeline and write the canonical Paged Stream Model
(layout.json) to stdout unless -o is given. Diagnostics are summarized on
stderr when present.

Options:
  --flavor <dir>        Flavor directory
  -o, --output <path>   Write layout.json to <path> instead of stdout
  --diagnostics <path>  Also write the diagnostics.json artifact
  --pps <path>          Also write the PPS artifact (one page or an array)
  --metadata key=value  Document metadata override (repeatable)
  --strict              Enable strict font registration
  -h, --help            Show this help
";

const DIAGNOSTICS_HELP: &str = "\
Usage: arrolio diagnostics --flavor <dir> <input.xml> [-o diag.json]
                           [--strict] [--metadata key=value]...

Run the flavor pipeline and write the canonical diagnostics.json artifact
to stdout unless -o is given. Diagnostics are summarized on stderr when
present.

Options:
  --flavor <dir>        Flavor directory
  -o, --output <path>   Write diagnostics.json to <path> instead of stdout
  --metadata key=value  Document metadata override (repeatable)
  --strict              Enable strict font registration
  -h, --help            Show this help
";

const CONTENT_HELP: &str = "\
Usage: arrolio content --flavor <dir> <input.xml> [-o content.json]

Convert flavor XML input into the canonical content.json artifact (stdout
unless -o is given).

Options:
  --flavor <dir>      Flavor directory
  -o, --output <path> Write content.json to <path> instead of stdout
  -h, --help          Show this help
";

const CHAM_HELP: &str = "\
Usage: arrolio cham <input.json> [-o content.json]

Convert a CHAM JSON document into the canonical content.json artifact
(stdout unless -o is given).

Options:
  -o, --output <path> Write content.json to <path> instead of stdout
  -h, --help          Show this help
";

const CSS_HELP: &str = "\
Usage: arrolio css <input.css> [-o layoutspec.json]

Compile a CSS Paged Media stylesheet into the canonical layoutspec.json
artifact (stdout unless -o is given). Diagnostics are printed to stderr;
a compile error exits with status 2.

Options:
  -o, --output <path> Write layoutspec.json to <path> instead of stdout
  -h, --help          Show this help
";

const FO_HELP: &str = "\
Usage: arrolio fo <input.xml> [-o layoutspec.json]

Compile an XSL-FO document into the canonical layoutspec.json artifact
(stdout unless -o is given). Diagnostics are printed to stderr; a compile
error exits with status 2.

Options:
  -o, --output <path> Write layoutspec.json to <path> instead of stdout
  -h, --help          Show this help
";

const FO_PDF_HELP: &str = "\
Usage: arrolio fo-pdf <input.fo> [-o out.pdf]
                       [--profile <name>] [--base-dir <dir>]
                       [--font-dir <dir>]... [--font name=path]...
                       [--page-master <name>] [--metadata key=value]...
                       [--icc-profile <icc>] [--output-condition <id>]
                       [--metadata-date <xmp-date>] [--events <jsonl>]
                       [--manifest <json>] [--stylesheet <xsl>]
                       [--param name=value]...

Render XSL-FO 1.1 XML directly to PDF in pure Rust (no JVM): compile,
lay out, lower to PSM/PPS and render with eikogram-pdf. Diagnostics are
summarized on stderr; an error exits with status 2.

Options:
  -o, --output <path>        Write PDF bytes to <path> (stdout otherwise)
  --profile <name>           pdf (default), pdfa4, pdfa4f, pdfa4e, pdfua2,
                             wtpdf1r, wtpdf1a, pdfa2b, pdfx4, pdfx1a2003
  --base-dir <dir>           Base directory for relative image src paths
  --font-dir <dir>           Extra font directory (repeatable)
  --font <name=path>         Explicit font family file override (repeatable)
  --page-master <name>       Page master to lay out on
  --metadata <key=value>     title, author, creator, producer, created,
                             modified, lang (repeatable)
  --icc-profile <path>       CMYK ICC profile for PDF/X profiles
  --output-condition <id>    PDF/X output condition (FOGRA39, Custom, ...)
  --metadata-date <date>     XMP metadata date for prepress profiles
  --events <path>            Write arrolio.layout_stream v1 JSON Lines
  --manifest <path>          Write the normalized PDF golden manifest JSON
  --stylesheet <path>        XSLT stylesheet to transform the XML input to FO
  --param <name=value>       Top-level XSLT parameter (repeatable)
  -h, --help                 Show this help
";

const XSLT_HELP: &str = "\
Usage: arrolio xslt <input.xml> --stylesheet <sheet.xsl> [-o out.fo]
                    [--param name=value]...

Transform an XML document with an XSLT 1.0/2.0/3.0 stylesheet through
moxml/leptris (no JVM) and write the XSL-FO output to stdout or -o.

Options:
  --stylesheet <path>   XSLT stylesheet
  --param <name=value>  Top-level stylesheet parameter (repeatable)
  -o, --output <path>   Write transform output to <path> instead of stdout
  -h, --help            Show this help
";

const FMT_HELP: &str = "\
Usage: arrolio fmt <file>

Parse a PSM, PPS or LayoutSpec model-language document (selected by the
leading dialect word: psm, pps or layoutspec) and print its canonical
model-language text to stdout.
";

const VALIDATE_HELP: &str = "\
Usage: arrolio validate <file.json>

Validate a JSON model document: it must parse as JSON, carry a `schema`
field naming a known Arrolio model (`arrolio.psm`, `arrolio.pps`,
`arrolio.content`, `arrolio.layoutspec` or `arrolio.diagnostics`) with a
supported `schema_version`, and deserialize into the corresponding model.
Exits 0 when valid, 2 when invalid, and 1 when the file cannot be read.
";

const PPS_HELP: &str = "\
Usage: arrolio pps <layout.json> [-o pps.json] [--diagnostics diag.json]

Read a Paged Stream Model document (layout.json), lower it to the Page
Presentation Stream (one page or an array, as written by `arrolio layout
--pps`) and write the PPS artifact to stdout unless -o is given.
`--diagnostics <path>` also writes the PPS lowering diagnostics artifact.

Options:
  -o, --output <path>   Write the PPS artifact to <path> instead of stdout
  --diagnostics <path>  Also write the lowering diagnostics.json artifact
  -h, --help            Show this help
";

const DIFF_HELP: &str = "\
Usage: arrolio diff <expected.json> <actual.json>

Structurally diff two JSON artifacts. Object key order and whitespace do
not count as differences: both files are parsed, canonicalized and compared
with JSON-pointer paths.

Prints `identical` and exits 0 when the documents are equal; prints one
line per difference (`<path> <kind>: expected=<value> actual=<value>`) and
exits 1 when they differ. Exits 2 when a file cannot be read or is not
valid JSON.

Options:
  -h, --help  Show this help
";

#[derive(Debug)]
struct CliError {
    code: i32,
    message: String,
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    fn validation(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }

    fn runtime(message: impl Into<String>) -> Self {
        Self {
            code: 1,
            message: message.into(),
        }
    }
}

#[derive(Debug, Default)]
struct Parsed {
    positionals: Vec<String>,
    values: BTreeMap<String, Vec<String>>,
    flags: BTreeSet<String>,
    help: bool,
}

impl Parsed {
    fn values(&self, name: &str) -> &[String] {
        self.values.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    fn last(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .and_then(|values| values.last())
            .map(String::as_str)
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }
}

fn canonical_option(name: &str) -> &str {
    match name {
        "--output" => "-o",
        other => other,
    }
}

fn parse_options(
    args: &[String],
    value_options: &[&str],
    flag_options: &[&str],
) -> Result<Parsed, CliError> {
    let mut parsed = Parsed::default();
    let mut index = 0usize;
    let mut options_done = false;
    while index < args.len() {
        let arg = &args[index];
        index += 1;
        if options_done || !arg.starts_with('-') || arg == "-" {
            parsed.positionals.push(arg.clone());
            continue;
        }
        if arg == "--" {
            options_done = true;
            continue;
        }
        let (raw_name, inline_value) = if arg.starts_with("--") {
            match arg.split_once('=') {
                Some((name, value)) => (name.to_string(), Some(value.to_string())),
                None => (arg.clone(), None),
            }
        } else {
            (arg.clone(), None)
        };
        if raw_name == "-h" || raw_name == "--help" {
            if inline_value.is_some() {
                return Err(CliError::usage(format!("option {raw_name} takes no value")));
            }
            parsed.help = true;
            continue;
        }
        let name = canonical_option(&raw_name).to_string();
        if flag_options.contains(&name.as_str()) {
            if inline_value.is_some() {
                return Err(CliError::usage(format!(
                    "option {raw_name} does not take a value"
                )));
            }
            parsed.flags.insert(name);
            continue;
        }
        if value_options.contains(&name.as_str()) {
            let value = match inline_value {
                Some(value) => value,
                None => {
                    let value = args.get(index).ok_or_else(|| {
                        CliError::usage(format!("missing value for option {raw_name}"))
                    })?;
                    index += 1;
                    value.clone()
                }
            };
            parsed.values.entry(name).or_default().push(value);
            continue;
        }
        return Err(CliError::usage(format!("unknown option: {raw_name}")));
    }
    Ok(parsed)
}

fn require_flavor(parsed: &Parsed, command: &str) -> Result<String, CliError> {
    parsed
        .last("--flavor")
        .map(str::to_string)
        .ok_or_else(|| CliError::usage(format!("{command} requires --flavor <dir>")))
}

fn single_input(parsed: &Parsed, command: &str) -> Result<String, CliError> {
    match parsed.positionals.as_slice() {
        [input] => Ok(input.clone()),
        [] => Err(CliError::usage(format!("{command} requires an input file"))),
        _ => Err(CliError::usage(format!(
            "{command} accepts exactly one input file"
        ))),
    }
}

fn two_inputs(parsed: &Parsed, command: &str) -> Result<(String, String), CliError> {
    match parsed.positionals.as_slice() {
        [expected, actual] => Ok((expected.clone(), actual.clone())),
        [] => Err(CliError::usage(format!(
            "{command} requires expected and actual JSON files"
        ))),
        [_] => Err(CliError::usage(format!(
            "{command} requires two input files: expected and actual"
        ))),
        _ => Err(CliError::usage(format!(
            "{command} accepts exactly two input files"
        ))),
    }
}

fn metadata_from(parsed: &Parsed) -> Result<Metadata, CliError> {
    let mut metadata = Metadata::new();
    for raw in parsed.values("--metadata") {
        let Some((key, value)) = raw.split_once('=') else {
            return Err(CliError::usage(format!(
                "invalid --metadata value `{raw}` (expected key=value)"
            )));
        };
        if key.is_empty() {
            return Err(CliError::usage(format!(
                "invalid --metadata value `{raw}` (empty key)"
            )));
        }
        metadata.insert(key.to_string(), Value::String(value.to_string()));
    }
    Ok(metadata)
}

fn conformance_from(parsed: &Parsed) -> Result<PdfConformance, CliError> {
    match parsed.last("--conformance") {
        None => Ok(PdfConformance::None),
        Some("pdfa4") => Ok(PdfConformance::PdfA4),
        Some("pdfa4f") => Ok(PdfConformance::PdfA4f),
        Some("pdfa4e") => Ok(PdfConformance::PdfA4e),
        Some("pdfua2") => Ok(PdfConformance::PdfUa2),
        Some(other) => Err(CliError::usage(format!(
            "unknown conformance profile `{other}` (expected pdfa4, pdfa4f, pdfa4e or pdfua2)"
        ))),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenderFormat {
    Pdf,
    Svg,
    Html,
    Epub,
}

fn render_format_from(parsed: &Parsed) -> Result<RenderFormat, CliError> {
    match parsed.last("--format") {
        None | Some("pdf") => Ok(RenderFormat::Pdf),
        Some("svg") => Ok(RenderFormat::Svg),
        Some("html") => Ok(RenderFormat::Html),
        Some("epub") => Ok(RenderFormat::Epub),
        Some(other) => Err(CliError::usage(format!(
            "unknown render format `{other}` (expected pdf, svg, html or epub)"
        ))),
    }
}

fn load_pipeline(flavor: &str, strict: bool) -> Result<ConfigDrivenPipeline, CliError> {
    ConfigDrivenPipeline::new(flavor)
        .map(|pipeline| pipeline.with_strict(strict))
        .map_err(|error| CliError::runtime(format!("cannot load flavor {flavor}: {error}")))
}

fn read_text(path: &str) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::runtime(format!("cannot read {path}: {error}")))
}

fn read_json_artifact(path: &str) -> Result<Value, CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| CliError::validation(format!("cannot read {path}: {error}")))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| CliError::validation(format!("invalid JSON in {path}: {error}")))?;
    arrolio::canonical::canonical_value(&value)
        .map_err(|error| CliError::validation(format!("cannot canonicalize {path}: {error}")))
}

fn format_difference(difference: &arrolio::diff::Difference) -> String {
    let render_value = |value: &Option<Value>| match value {
        Some(value) => value.to_string(),
        None => "nil".to_string(),
    };
    format!(
        "{} {}: expected={} actual={}",
        difference.path,
        difference.kind.as_str(),
        render_value(&difference.expected),
        render_value(&difference.actual)
    )
}

fn write_text(path: Option<&str>, text: &str) -> Result<(), CliError> {
    match path {
        Some(path) => std::fs::write(path, text)
            .map_err(|error| CliError::runtime(format!("cannot write {path}: {error}"))),
        None => write_stdout(text.as_bytes()),
    }
}

fn write_bytes(path: Option<&str>, bytes: &[u8]) -> Result<(), CliError> {
    match path {
        Some(path) => std::fs::write(path, bytes)
            .map_err(|error| CliError::runtime(format!("cannot write {path}: {error}"))),
        None => write_stdout(bytes),
    }
}

fn write_stdout(bytes: &[u8]) -> Result<(), CliError> {
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(bytes)
        .and_then(|()| stdout.flush())
        .map_err(|error| CliError::runtime(format!("cannot write to stdout: {error}")))
}

fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

fn print_diagnostics_summary(diagnostics: &[Diagnostic]) {
    if diagnostics.is_empty() {
        return;
    }
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut infos = 0usize;
    let mut by_code: BTreeMap<(String, &'static str), usize> = BTreeMap::new();
    for diagnostic in diagnostics {
        match diagnostic.severity {
            Severity::Error => errors += 1,
            Severity::Warning => warnings += 1,
            Severity::Info => infos += 1,
        }
        *by_code
            .entry((diagnostic.code.clone(), severity_label(diagnostic.severity)))
            .or_insert(0) += 1;
    }
    eprintln!(
        "{PROGRAM}: diagnostics: {} total ({errors} error, {warnings} warning, {infos} info)",
        diagnostics.len()
    );
    for ((code, severity), count) in by_code {
        eprintln!("{PROGRAM}: diagnostics: {code} ({severity}) x{count}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(0) => {}
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("{PROGRAM}: {}", error.message);
            std::process::exit(error.code);
        }
    }
}

fn run(args: &[String]) -> Result<i32, CliError> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "missing command (run `arrolio --help` for usage)",
        ));
    };
    let rest = &args[1..];
    match command {
        "--help" | "-h" | "help" => {
            if command == "help" {
                match rest.first().map(String::as_str) {
                    None => write_stdout(HELP.as_bytes()).map(|()| 0),
                    Some(topic) => print_command_help(topic).map(|()| 0),
                }
            } else {
                write_stdout(HELP.as_bytes()).map(|()| 0)
            }
        }
        "--version" | "-V" => write_stdout(format!("{PROGRAM} {VERSION}\n").as_bytes()).map(|()| 0),
        "render" => cmd_render(rest).map(|()| 0),
        "layout" => cmd_layout(rest).map(|()| 0),
        "pps" => cmd_pps(rest).map(|()| 0),
        "diagnostics" => cmd_diagnostics(rest).map(|()| 0),
        "content" => cmd_content(rest).map(|()| 0),
        "cham" => cmd_cham(rest).map(|()| 0),
        "css" => cmd_css(rest).map(|()| 0),
        "fo" => cmd_fo(rest).map(|()| 0),
        "fo-pdf" => cmd_fo_pdf(rest).map(|()| 0),
        "xslt" => cmd_xslt(rest).map(|()| 0),
        "fmt" => cmd_fmt(rest).map(|()| 0),
        "diff" => cmd_diff(rest),
        "validate" => cmd_validate(rest).map(|()| 0),
        other => Err(CliError::usage(format!(
            "unknown command `{other}` (run `arrolio --help` for usage)"
        ))),
    }
}

fn command_help(topic: &str) -> Option<&'static str> {
    match topic {
        "render" => Some(RENDER_HELP),
        "layout" => Some(LAYOUT_HELP),
        "pps" => Some(PPS_HELP),
        "diagnostics" => Some(DIAGNOSTICS_HELP),
        "content" => Some(CONTENT_HELP),
        "cham" => Some(CHAM_HELP),
        "css" => Some(CSS_HELP),
        "fo" => Some(FO_HELP),
        "fo-pdf" => Some(FO_PDF_HELP),
        "xslt" => Some(XSLT_HELP),
        "fmt" => Some(FMT_HELP),
        "diff" => Some(DIFF_HELP),
        "validate" => Some(VALIDATE_HELP),
        _ => None,
    }
}

fn print_command_help(topic: &str) -> Result<(), CliError> {
    match command_help(topic) {
        Some(help) => write_stdout(help.as_bytes()),
        None => Err(CliError::usage(format!("unknown command `{topic}`"))),
    }
}

fn cmd_render(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(
        args,
        &[
            "--flavor",
            "-o",
            "--format",
            "--conformance",
            "--metadata",
            "--pages",
        ],
        &["--strict"],
    )?;
    if parsed.help {
        return write_stdout(RENDER_HELP.as_bytes());
    }
    let input = single_input(&parsed, "render")?;
    let flavor = require_flavor(&parsed, "render")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let metadata = metadata_from(&parsed)?;
    let conformance = conformance_from(&parsed)?;
    let format = render_format_from(&parsed)?;
    let page_range = parsed
        .last("--pages")
        .map(PageRange::parse)
        .transpose()
        .map_err(|error| CliError::usage(error.to_string()))?;
    if format != RenderFormat::Pdf && conformance != PdfConformance::None {
        return Err(CliError::usage(
            "--conformance is only supported with --format pdf",
        ));
    }
    if page_range.is_some() && !matches!(format, RenderFormat::Pdf | RenderFormat::Svg) {
        return Err(CliError::usage(
            "--pages is only supported with --format pdf or svg",
        ));
    }
    let xml = read_text(&input)?;
    let pipeline = load_pipeline(&flavor, parsed.flag("--strict"))?;
    match format {
        RenderFormat::Pdf => {
            let report = facade::render_pdf_report_for_pages(
                &xml,
                &pipeline,
                &metadata,
                conformance,
                page_range,
            )
            .map_err(|error| CliError::runtime(error.to_string()))?;
            print_diagnostics_summary(&report.diagnostics);
            write_bytes(output_path.as_deref(), &report.bytes)
        }
        RenderFormat::Svg => {
            let layout = facade::layout_flavor(&xml, &pipeline, &metadata)
                .map_err(|error| CliError::runtime(error.to_string()))?;
            print_diagnostics_summary(&layout.psm.diagnostics);
            let documents = facade::render_svg_pages(&layout);
            let indices = page_range
                .map(|range| range.indices(layout.pps.len()))
                .transpose()
                .map_err(|error| CliError::validation(error.to_string()))?;
            write_svg_pages(output_path.as_deref(), &layout, &documents, indices)
        }
        RenderFormat::Html => {
            let layout = facade::layout_flavor(&xml, &pipeline, &metadata)
                .map_err(|error| CliError::runtime(error.to_string()))?;
            print_diagnostics_summary(&layout.psm.diagnostics);
            let html = facade::render_fixed_layout_html(&layout);
            write_text(output_path.as_deref(), &html)
        }
        RenderFormat::Epub => {
            let layout = facade::layout_flavor(&xml, &pipeline, &metadata)
                .map_err(|error| CliError::runtime(error.to_string()))?;
            print_diagnostics_summary(&layout.psm.diagnostics);
            let bytes = facade::render_fixed_layout_epub(&layout)
                .map_err(|error| CliError::runtime(error.to_string()))?;
            write_bytes(output_path.as_deref(), &bytes)
        }
    }
}

fn write_svg_pages(
    output_path: Option<&str>,
    layout: &facade::PipelineOutput,
    documents: &[String],
    indices: Option<(usize, usize)>,
) -> Result<(), CliError> {
    let selected: Vec<(u32, &String)> = layout
        .pps
        .iter()
        .zip(documents)
        .enumerate()
        .filter(|(index, _)| indices.is_none_or(|(start, end)| *index >= start && *index < end))
        .map(|(_, (page, document))| (page.page.number, document))
        .collect();
    match output_path {
        None => {
            for (_, document) in &selected {
                write_stdout(document.as_bytes())?;
            }
            Ok(())
        }
        Some(path) if selected.len() > 1 => {
            for (page, document) in &selected {
                let page_path = format!("{path}.p{page}.svg");
                write_text(Some(&page_path), document)?;
            }
            Ok(())
        }
        Some(path) => write_text(
            Some(path),
            selected
                .first()
                .map_or("", |(_, document)| document.as_str()),
        ),
    }
}

fn cmd_pps(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["-o", "--diagnostics"], &[])?;
    if parsed.help {
        return write_stdout(PPS_HELP.as_bytes());
    }
    let input = single_input(&parsed, "pps")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let diagnostics_path = parsed.last("--diagnostics").map(str::to_string);
    let source = read_text(&input)?;
    let validated =
        facade::validate_json(&source).map_err(|error| CliError::validation(error.to_string()))?;
    let document = match validated.into_model() {
        facade::ModelDocument::Psm(document) => document,
        _ => {
            return Err(CliError::validation(format!(
                "{input} is not an arrolio.psm document"
            )));
        }
    };
    let (pages, diagnostics) = arrolio::pps::lower_psm_with_diagnostics(&document);
    let pps_text =
        facade::pps_json(&pages).map_err(|error| CliError::validation(error.to_string()))?;
    if let Some(path) = diagnostics_path.as_deref() {
        let diagnostics_text = facade::diagnostics_json(&diagnostics)
            .map_err(|error| CliError::validation(error.to_string()))?;
        write_text(Some(path), &diagnostics_text)?;
    }
    write_text(output_path.as_deref(), &pps_text)?;
    print_diagnostics_summary(&diagnostics);
    Ok(())
}

fn cmd_diff(args: &[String]) -> Result<i32, CliError> {
    let parsed = parse_options(args, &[], &[])?;
    if parsed.help {
        write_stdout(DIFF_HELP.as_bytes())?;
        return Ok(0);
    }
    let (expected_path, actual_path) = two_inputs(&parsed, "diff")?;
    let expected = read_json_artifact(&expected_path)?;
    let actual = read_json_artifact(&actual_path)?;
    let result = arrolio::diff::diff_json(&expected, &actual);
    if result.equal {
        write_stdout(b"identical\n")?;
        return Ok(0);
    }
    for difference in &result.differences {
        let line = format!("{}\n", format_difference(difference));
        write_stdout(line.as_bytes())?;
    }
    Ok(1)
}

fn cmd_layout(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(
        args,
        &["--flavor", "-o", "--diagnostics", "--pps", "--metadata"],
        &["--strict"],
    )?;
    if parsed.help {
        return write_stdout(LAYOUT_HELP.as_bytes());
    }
    let input = single_input(&parsed, "layout")?;
    let flavor = require_flavor(&parsed, "layout")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let diagnostics_path = parsed.last("--diagnostics").map(str::to_string);
    let pps_path = parsed.last("--pps").map(str::to_string);
    let metadata = metadata_from(&parsed)?;
    let xml = read_text(&input)?;
    let pipeline = load_pipeline(&flavor, parsed.flag("--strict"))?;
    let layout_output = facade::layout_flavor(&xml, &pipeline, &metadata)
        .map_err(|error| CliError::runtime(error.to_string()))?;
    let layout_text = layout_output
        .layout_json()
        .map_err(|error| CliError::validation(error.to_string()))?;
    let diagnostics_text = layout_output
        .diagnostics_json()
        .map_err(|error| CliError::validation(error.to_string()))?;
    let pps_text = layout_output
        .pps_json()
        .map_err(|error| CliError::validation(error.to_string()))?;
    if let Some(path) = diagnostics_path.as_deref() {
        write_text(Some(path), &diagnostics_text)?;
    }
    if let Some(path) = pps_path.as_deref() {
        write_text(Some(path), &pps_text)?;
    }
    write_text(output_path.as_deref(), &layout_text)?;
    print_diagnostics_summary(&layout_output.psm.diagnostics);
    Ok(())
}

fn cmd_diagnostics(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["--flavor", "-o", "--metadata"], &["--strict"])?;
    if parsed.help {
        return write_stdout(DIAGNOSTICS_HELP.as_bytes());
    }
    let input = single_input(&parsed, "diagnostics")?;
    let flavor = require_flavor(&parsed, "diagnostics")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let metadata = metadata_from(&parsed)?;
    let xml = read_text(&input)?;
    let pipeline = load_pipeline(&flavor, parsed.flag("--strict"))?;
    let layout_output = facade::layout_flavor(&xml, &pipeline, &metadata)
        .map_err(|error| CliError::runtime(error.to_string()))?;
    let diagnostics_text = layout_output
        .diagnostics_json()
        .map_err(|error| CliError::validation(error.to_string()))?;
    write_text(output_path.as_deref(), &diagnostics_text)?;
    print_diagnostics_summary(&layout_output.psm.diagnostics);
    Ok(())
}

fn cmd_content(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["--flavor", "-o"], &[])?;
    if parsed.help {
        return write_stdout(CONTENT_HELP.as_bytes());
    }
    let input = single_input(&parsed, "content")?;
    let flavor = require_flavor(&parsed, "content")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let xml = read_text(&input)?;
    let pipeline = load_pipeline(&flavor, false)?;
    let content = facade::content_from_xml(&xml, &pipeline)
        .map_err(|error| CliError::validation(error.to_string()))?;
    let content_text =
        facade::content_json(&content).map_err(|error| CliError::validation(error.to_string()))?;
    write_text(output_path.as_deref(), &content_text)
}

fn cmd_cham(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["-o"], &[])?;
    if parsed.help {
        return write_stdout(CHAM_HELP.as_bytes());
    }
    let input = single_input(&parsed, "cham")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let json = read_text(&input)?;
    let content = facade::content_from_cham(&json)
        .map_err(|error| CliError::validation(error.to_string()))?;
    let content_text =
        facade::content_json(&content).map_err(|error| CliError::validation(error.to_string()))?;
    write_text(output_path.as_deref(), &content_text)
}

fn cmd_css(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["-o"], &[])?;
    if parsed.help {
        return write_stdout(CSS_HELP.as_bytes());
    }
    let input = single_input(&parsed, "css")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let source = read_text(&input)?;
    let compiled = arrolio::css::compile(&source);
    print_diagnostics_summary(&compiled.diagnostics);
    if compiled
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return Err(CliError::validation(
            "CSS compilation failed with error diagnostics",
        ));
    }
    let text = facade::layoutspec_json(&compiled.layout_spec)
        .map_err(|error| CliError::validation(error.to_string()))?;
    write_text(output_path.as_deref(), &text)
}

fn cmd_fo(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["-o"], &[])?;
    if parsed.help {
        return write_stdout(FO_HELP.as_bytes());
    }
    let input = single_input(&parsed, "fo")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let source = read_text(&input)?;
    let compiled = arrolio::fo::compile(&source)
        .map_err(|error| CliError::validation(format!("FO compilation failed: {error}")))?;
    print_diagnostics_summary(&compiled.diagnostics);
    if compiled
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return Err(CliError::validation(
            "FO compilation failed with error diagnostics",
        ));
    }
    let text = facade::layoutspec_json(&compiled.layout_spec)
        .map_err(|error| CliError::validation(error.to_string()))?;
    write_text(output_path.as_deref(), &text)
}

fn xslt_params_from(
    parsed: &Parsed,
) -> Result<std::collections::BTreeMap<String, String>, CliError> {
    let mut params = std::collections::BTreeMap::new();
    for raw in parsed.values("--param") {
        let Some((name, value)) = raw.split_once('=') else {
            return Err(CliError::usage(format!(
                "invalid --param value `{raw}` (expected name=value)"
            )));
        };
        if name.is_empty() {
            return Err(CliError::usage(format!(
                "invalid --param value `{raw}` (empty name)"
            )));
        }
        params.insert(name.to_string(), value.to_string());
    }
    Ok(params)
}

fn cmd_xslt(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &["-o", "--stylesheet", "--param"], &[])?;
    if parsed.help {
        return write_stdout(XSLT_HELP.as_bytes());
    }
    let input = single_input(&parsed, "xslt")?;
    let stylesheet_path = parsed
        .last("--stylesheet")
        .ok_or_else(|| CliError::usage("xslt requires --stylesheet <path>"))?;
    let source = read_text(&input)?;
    let stylesheet = read_text(stylesheet_path)?;
    let params = xslt_params_from(&parsed)?;
    let transformed = arrolio::xslt::transform(&source, &stylesheet, &params)
        .map_err(|error| CliError::validation(format!("XSLT transform failed: {error}")))?;
    write_text(parsed.last("-o"), &transformed.output)
}

fn cmd_fo_pdf(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(
        args,
        &[
            "-o",
            "--profile",
            "--base-dir",
            "--font-dir",
            "--font",
            "--page-master",
            "--metadata",
            "--icc-profile",
            "--output-condition",
            "--metadata-date",
            "--events",
            "--manifest",
            "--stylesheet",
            "--param",
        ],
        &[],
    )?;
    if parsed.help {
        return write_stdout(FO_PDF_HELP.as_bytes());
    }
    let input = single_input(&parsed, "fo-pdf")?;
    let output_path = parsed.last("-o").map(str::to_string);
    let input_source = read_text(&input)?;
    let params = xslt_params_from(&parsed)?;
    let source = if let Some(stylesheet_path) = parsed.last("--stylesheet") {
        let stylesheet = read_text(stylesheet_path)?;
        arrolio::xslt::transform(&input_source, &stylesheet, &params)
            .map_err(|error| CliError::validation(format!("XSLT transform failed: {error}")))?
            .output
    } else {
        if !params.is_empty() {
            return Err(CliError::usage("--param requires --stylesheet"));
        }
        input_source
    };
    let profile = match parsed.last("--profile") {
        Some(name) => {
            FoOutputProfile::from_name(name).map_err(|error| CliError::usage(error.to_string()))?
        }
        None => FoOutputProfile::Pdf,
    };
    let mut font_paths = std::collections::BTreeMap::new();
    for raw in parsed.values("--font") {
        let Some((name, path)) = raw.split_once('=') else {
            return Err(CliError::usage(format!(
                "invalid --font value `{raw}` (expected name=path)"
            )));
        };
        if name.is_empty() || path.is_empty() {
            return Err(CliError::usage(format!(
                "invalid --font value `{raw}` (empty name or path)"
            )));
        }
        font_paths.insert(name.to_string(), path.to_string());
    }
    let metadata_map = metadata_from(&parsed)?;
    let metadata = fo_pdf_metadata(&metadata_map);
    let icc_profile = parsed
        .last("--icc-profile")
        .map(|path| {
            std::fs::read(path)
                .map_err(|error| CliError::runtime(format!("cannot read {path}: {error}")))
        })
        .transpose()?;
    let emit_events = parsed.last("--events").is_some();
    let options = FoRenderOptions {
        base_dir: parsed.last("--base-dir").map(std::path::PathBuf::from),
        font_dirs: parsed
            .values("--font-dir")
            .iter()
            .map(std::path::PathBuf::from)
            .collect(),
        font_paths,
        page_master: parsed.last("--page-master").map(str::to_string),
        metadata,
        profile,
        icc_profile,
        output_condition: parsed.last("--output-condition").map(str::to_string),
        metadata_date: parsed.last("--metadata-date").map(str::to_string),
        emit_layout_stream: emit_events,
        ..FoRenderOptions::default()
    };
    let report = arrolio::fo_pdf::render_pdf(&source, &options)
        .map_err(|error| CliError::validation(format!("FO to PDF failed: {error}")))?;
    print_diagnostics_summary(&report.diagnostics);
    if report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return Err(CliError::validation(
            "FO to PDF failed with error diagnostics",
        ));
    }
    if let Some(path) = parsed.last("--events") {
        let events = report.layout_stream_jsonl.clone().unwrap_or_default();
        write_text(Some(path), &events)?;
    }
    if let Some(path) = parsed.last("--manifest") {
        let fixture = std::path::Path::new(&input)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| input.clone());
        let manifest =
            arrolio::fo_manifest::normalized_manifest_json(&source, &fixture, &options, &report)
                .map_err(|error| CliError::validation(error.to_string()))?;
        write_text(Some(path), &manifest)?;
    }
    write_bytes(output_path.as_deref(), &report.bytes)
}

fn fo_pdf_metadata(metadata: &Metadata) -> arrolio::render_pdf::DocumentMetadata {
    let mut document = arrolio::render_pdf::DocumentMetadata::default();
    for (key, value) in metadata {
        let Value::String(text) = value else {
            continue;
        };
        match key.as_str() {
            "title" => document.title = Some(text.clone()),
            "author" => document.author = Some(text.clone()),
            "producer" => document.producer = Some(text.clone()),
            "creator" | "creator_tool" => document.creator_tool = Some(text.clone()),
            "created" | "created_at" => document.created_at = Some(text.clone()),
            "modified" | "modified_at" => document.modified_at = Some(text.clone()),
            "lang" | "language" => document.lang = Some(text.clone()),
            _ => {}
        }
    }
    document
}

fn cmd_fmt(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &[], &[])?;
    if parsed.help {
        return write_stdout(FMT_HELP.as_bytes());
    }
    let input = single_input(&parsed, "fmt")?;
    let source = read_text(&input)?;
    let formatted = facade::format_model_language(&source)
        .map_err(|error| CliError::validation(error.to_string()))?;
    write_stdout(formatted.as_bytes())
}

fn cmd_validate(args: &[String]) -> Result<(), CliError> {
    let parsed = parse_options(args, &[], &[])?;
    if parsed.help {
        return write_stdout(VALIDATE_HELP.as_bytes());
    }
    let input = single_input(&parsed, "validate")?;
    let source = read_text(&input)?;
    let validated =
        facade::validate_json(&source).map_err(|error| CliError::validation(error.to_string()))?;
    let line = format!(
        "{input}: valid {} ({})\n",
        validated.schema(),
        validated.schema_version()
    );
    write_stdout(line.as_bytes())
}
