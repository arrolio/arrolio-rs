//! PDF comparison and text-extraction harnesses mirroring Ruby
//! `Arrolio::Harness`.

pub mod differential;
pub mod image_probe;
pub mod pdf_diff;
pub mod pixel_diff;
pub mod text_diff;
pub mod text_extractor;
pub mod verapdf;
pub mod visual_diff;

use std::process::{Command, Stdio};

/// Checks whether an executable is found on `PATH` by running `which`,
/// mirroring Ruby's `Open3.capture3('which', tool)` availability probes.
/// Never panics when `which` itself is missing.
pub(crate) fn tool_on_path(tool: &str) -> bool {
    Command::new("which")
        .arg(tool)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
