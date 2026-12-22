use std::fs;
use std::path::PathBuf;
use std::process::Command;

use arrolio::content::Content;
use arrolio::epub::{render_epub, render_fixed_layout_epub_from_psm};
use arrolio::psm::LayoutDocument;

fn run_epubcheck(path: &PathBuf) {
    let output = if let Ok(jar) = std::env::var("EPUBCHECK_JAR") {
        Command::new("java")
            .arg("-jar")
            .arg(jar)
            .arg(path)
            .output()
            .expect("java runs epubcheck")
    } else {
        Command::new("epubcheck")
            .arg(path)
            .output()
            .expect("epubcheck runs")
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "epubcheck failed for {}:\n{stdout}\n{stderr}",
        path.display()
    );
    println!(
        "epubcheck gate: {} passed ({})",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("epub"),
        stdout
            .lines()
            .find(|line| line.contains("Messages:"))
            .unwrap_or("no summary")
    );
}

#[test]
fn sample_epubs_pass_epubcheck() {
    if std::env::var_os("EPUBCHECK_JAR").is_none()
        && Command::new("epubcheck").arg("--version").output().is_err()
    {
        println!("epubcheck gate: skipped (set EPUBCHECK_JAR or install epubcheck)");
        return;
    }
    let content: Content = serde_json::from_str(include_str!(
        "../../../schemas/fixtures/content/valid-minimal.json"
    ))
    .expect("valid minimal content");
    let reflowable = render_epub(&content).expect("reflowable epub bytes");
    let psm: LayoutDocument = serde_json::from_str(include_str!(
        "../../../schemas/fixtures/psm/valid-minimal.json"
    ))
    .expect("valid minimal psm");
    let fixed = render_fixed_layout_epub_from_psm(&psm).expect("fixed-layout epub bytes");

    let temp = std::env::temp_dir();
    let pid = std::process::id();
    let reflowable_path = temp.join(format!("arrolio-reflowable-{pid}.epub"));
    let fixed_path = temp.join(format!("arrolio-fixed-{pid}.epub"));
    fs::write(&reflowable_path, &reflowable).expect("reflowable epub writes");
    fs::write(&fixed_path, &fixed).expect("fixed-layout epub writes");

    run_epubcheck(&reflowable_path);
    run_epubcheck(&fixed_path);
    let _ = fs::remove_file(&reflowable_path);
    let _ = fs::remove_file(&fixed_path);
}
