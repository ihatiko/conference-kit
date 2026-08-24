use base64::{engine::general_purpose::STANDARD, Engine};
use crate::deck::{Slide, SlideContent};
use crate::pipeline::PipelineError;
use pdfium_render::prelude::*;
use std::path::Path;

/// Notes-page PDF exports are portrait; ordinary slide decks are landscape.
/// ponytail: aspect-ratio heuristic, not a content-based detector — upgrade
/// to inspecting text-layer position if false positives show up in practice.
pub fn is_portrait(width_pts: f32, height_pts: f32) -> bool {
    height_pts > width_pts
}

fn pdfium_arch_dir() -> &'static str {
    if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }
}

/// Binds to the vendored Pdfium dylib at runtime (macOS has no static Pdfium
/// build). Tries, in order: the packaged `.app`'s Resources dir (Task 2's
/// `bundle.resources` layout), the vendored dylib relative to this crate
/// (so `cargo test`/`cargo run` work without a bundle), then a system-wide
/// install as a last resort.
fn bind_pdfium() -> Result<Pdfium, PipelineError> {
    let arch_dir = pdfium_arch_dir();

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(macos_dir) = exe_path.parent() {
            let resources_dir = macos_dir.join("../Resources/vendor/pdfium").join(arch_dir);
            if let Ok(bindings) = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(resources_dir.to_string_lossy().as_ref())) {
                return Ok(Pdfium::new(bindings));
            }
        }
    }

    let dev_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vendor/pdfium").join(arch_dir);
    if let Ok(bindings) = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(dev_dir.to_string_lossy().as_ref())) {
        return Ok(Pdfium::new(bindings));
    }

    Pdfium::bind_to_system_library()
        .map(Pdfium::new)
        .map_err(|e| PipelineError::PdfRenderingFailed(format!("no Pdfium library found: {e}")))
}

pub fn render_pdf(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let pdfium = bind_pdfium()?;

    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;

    let render_config = PdfRenderConfig::new()
        .set_target_width(1920)
        .set_maximum_height(1920);

    let mut slides = Vec::new();
    for page in document.pages().iter() {
        let is_portrait = is_portrait(page.width().value, page.height().value);

        let bitmap = page
            .render_with_config(&render_config)
            .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;
        let image = bitmap
            .as_image()
            .map_err(|_| PipelineError::PdfRenderingFailed("bitmap-to-image failed".into()))?;

        let mut png_bytes = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;

        slides.push(Slide {
            content: SlideContent::Image { base64_png: STANDARD.encode(png_bytes) },
            notes: None,
            is_probably_notes_export: is_portrait,
            overlays: Vec::new(),
        });
    }

    Ok(slides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widescreen_16_9_is_landscape() {
        assert!(!is_portrait(960.0, 540.0));
    }

    #[test]
    fn us_letter_is_portrait() {
        assert!(is_portrait(612.0, 792.0));
    }

    #[test]
    fn square_page_is_not_portrait() {
        assert!(!is_portrait(500.0, 500.0));
    }

    use printpdf::{Mm, PdfDocument};

    fn write_test_pdf(path: &Path, pages: &[(f32, f32)]) {
        let (doc, page1, layer1) = PdfDocument::new(
            "test",
            Mm(pages[0].0 * 0.352_778),
            Mm(pages[0].1 * 0.352_778),
            "layer1",
        );
        let _ = (page1, layer1);
        for (i, (w, h)) in pages.iter().enumerate().skip(1) {
            doc.add_page(Mm(w * 0.352_778), Mm(h * 0.352_778), format!("layer{i}"));
        }
        doc.save(&mut std::io::BufWriter::new(std::fs::File::create(path).unwrap()))
            .unwrap();
    }

    #[test]
    fn render_pdf_returns_one_slide_per_page_with_correct_orientation_flag() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("two-page.pdf");
        write_test_pdf(&pdf_path, &[(960.0, 540.0), (612.0, 792.0)]);

        let slides = render_pdf(&pdf_path).expect("render_pdf should succeed");

        assert_eq!(slides.len(), 2);
        assert!(!slides[0].is_probably_notes_export, "landscape page flagged as notes export");
        assert!(slides[1].is_probably_notes_export, "portrait page not flagged as notes export");
        for slide in &slides {
            assert!(slide.notes.is_none(), "PDF slides never carry structured notes");
            match &slide.content {
                SlideContent::Image { base64_png } => assert!(!base64_png.is_empty()),
                SlideContent::Html { .. } => panic!("PDF slides must render as Image, not Html"),
            }
        }

        std::fs::remove_dir_all(&dir).ok();
    }
}
