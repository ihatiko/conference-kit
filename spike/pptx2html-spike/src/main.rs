use pptx2html_core::{convert_file_with_metadata, get_info};
use std::path::PathBuf;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: pptx2html-spike <fixtures-dir>");
    let mut failures = Vec::new();

    for entry in std::fs::read_dir(&dir).expect("read fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("pptx") {
            continue;
        }

        match get_info(&path) {
            Ok(info) => println!(
                "{}: {} slides, {}x{}",
                path.display(),
                info.slide_count,
                info.width_px,
                info.height_px
            ),
            Err(e) => {
                println!("{}: get_info FAILED: {e}", path.display());
                failures.push(path.clone());
                continue;
            }
        }

        match convert_file_with_metadata(&path) {
            Ok(result) => {
                let out = PathBuf::from(&dir).join(format!(
                    "{}.html",
                    path.file_stem().unwrap().to_string_lossy()
                ));
                std::fs::write(&out, &result.html).expect("write html");
                println!(
                    "  -> {} ({} bytes), {} diagnostics, {} unresolved elements",
                    out.display(),
                    result.html.len(),
                    result.diagnostics().len(),
                    result.unresolved_elements.len()
                );
            }
            Err(e) => {
                println!("{}: convert FAILED: {e}", path.display());
                failures.push(path);
            }
        }
    }

    if !failures.is_empty() {
        eprintln!("\n{} file(s) failed:", failures.len());
        for f in &failures {
            eprintln!("  {}", f.display());
        }
        std::process::exit(1);
    }
}
