//! Benchmark harness with machine-readable output (arrolio-rs#130).
//!
//! Times the config-driven pipeline on one document: the PSM layout pass and
//! the full PDF render (layout + PDF write), each repeated `--runs` times
//! after one warm-up pass, and prints a JSON object whose fields are stable
//! across runs. The website performance page cites numbers produced by it.
//!
//! ```sh
//! cargo run --release -p arrolio --example benchmark -- \
//!     <input.xml> <flavor_dir> [--runs N] [--json out.json]
//! ```

use std::env;
use std::fs;
use std::process::ExitCode;
use std::time::Instant;

use arrolio::config_driven_pipeline::ConfigDrivenPipeline;
use arrolio::content_model::Metadata;
use arrolio::facade;
use arrolio::render_pdf::PdfConformance;
use serde_json::{json, Map, Value};

fn usage() -> String {
    "usage: benchmark <input.xml> <flavor_dir> [--runs N] [--json out.json]".to_string()
}

/// Milliseconds as f64, rounded to three decimals (microsecond resolution).
fn ms(seconds: f64) -> f64 {
    (seconds * 1_000_000.0).round() / 1_000.0
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

fn summary(times: &[f64]) -> Value {
    let mut sorted = times.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = if sorted.len() % 2 == 1 {
        sorted[sorted.len() / 2]
    } else {
        (sorted[sorted.len() / 2 - 1] + sorted[sorted.len() / 2]) / 2.0
    };
    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
    json!({
        "min": ms(sorted[0]),
        "median": ms(median),
        "p95": ms(percentile(&sorted, 0.95)),
        "max": ms(sorted[sorted.len() - 1]),
        "mean": ms(mean),
    })
}

fn run() -> Result<Value, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut runs: usize = 5;
    let mut json_out: Option<String> = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => {
                let value = args.next().ok_or_else(usage)?;
                runs = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --runs value `{value}`"))?;
                if runs == 0 {
                    return Err("--runs must be at least 1".to_string());
                }
            }
            "--json" => json_out = Some(args.next().ok_or_else(usage)?),
            "-h" | "--help" => return Err(usage()),
            other if other.starts_with("--") => {
                return Err(format!("unknown option `{other}`\n{}", usage()))
            }
            other => positional.push(other.to_string()),
        }
    }
    if positional.len() != 2 {
        return Err(usage());
    }
    let input = &positional[0];
    let flavor_dir = &positional[1];

    let xml = fs::read_to_string(input).map_err(|error| format!("read {input}: {error}"))?;
    let pipeline = ConfigDrivenPipeline::new(flavor_dir)
        .map_err(|error| format!("load flavor {flavor_dir}: {error}"))?;
    let metadata = Metadata::new();

    // One warm-up pass: font discovery, flavor parsing and OS caches are
    // excluded from the measured runs.
    let warm = facade::layout_flavor(&xml, &pipeline, &metadata)
        .map_err(|error| format!("layout: {error}"))?;
    facade::render_pdf_report(&xml, &pipeline, &metadata, PdfConformance::PdfA4)
        .map_err(|error| format!("render_pdf: {error}"))?;

    let mut layout_ms = Vec::with_capacity(runs);
    let mut render_ms = Vec::with_capacity(runs);
    let mut pdf_bytes = 0usize;
    for _ in 0..runs {
        let started = Instant::now();
        facade::layout_flavor(&xml, &pipeline, &metadata)
            .map_err(|error| format!("layout: {error}"))?;
        layout_ms.push(started.elapsed().as_secs_f64() * 1000.0);

        let started = Instant::now();
        let report = facade::render_pdf_report(&xml, &pipeline, &metadata, PdfConformance::PdfA4)
            .map_err(|error| format!("render_pdf: {error}"))?;
        render_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        pdf_bytes = report.bytes.len();
    }

    let layout_json = warm
        .layout_json()
        .map_err(|error| format!("layout.json: {error}"))?;
    let mut object = Map::new();
    object.insert("tool".to_string(), json!("arrolio-benchmark"));
    object.insert("arrolio".to_string(), json!(env!("CARGO_PKG_VERSION")));
    object.insert("input".to_string(), json!(input));
    object.insert("flavor".to_string(), json!(flavor_dir));
    object.insert("conformance".to_string(), json!("pdfa4"));
    object.insert("runs".to_string(), json!(runs));
    object.insert("pages".to_string(), json!(warm.psm.pages.len()));
    object.insert("pdf_bytes".to_string(), json!(pdf_bytes));
    object.insert("layout_json_bytes".to_string(), json!(layout_json.len()));
    object.insert("diagnostics".to_string(), json!(warm.psm.diagnostics.len()));
    object.insert("stable".to_string(), json!(warm.stable));
    object.insert("layout_ms".to_string(), summary(&layout_ms));
    object.insert("render_pdf_ms".to_string(), summary(&render_ms));
    let value = Value::Object(object);
    if let Some(path) = json_out {
        fs::write(&path, format!("{}\n", value))
            .map_err(|error| format!("write {path}: {error}"))?;
    }
    Ok(value)
}

fn main() -> ExitCode {
    match run() {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("benchmark: {message}");
            ExitCode::FAILURE
        }
    }
}
