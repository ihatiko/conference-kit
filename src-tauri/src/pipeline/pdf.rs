use base64::{engine::general_purpose::STANDARD, Engine};
use crate::deck::{Slide, SlideContent};
use crate::pipeline::PipelineError;
use image::ImageEncoder;
use pdfium_render::prelude::*;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Notes-page PDF exports are portrait; ordinary slide decks are landscape.
/// The answer only makes the app ask the speaker before showing the file
/// (see `needsConfirmation`), so a rare portrait deck costs one click, and
/// the speaker, not a guess, has the last word.
pub fn is_portrait(width_pts: f32, height_pts: f32) -> bool {
    height_pts > width_pts
}

/// A LaTeX Beamer page made with `show notes on second screen=right`: the
/// slide on the left half, its notes page on the right. Two 4:3 slides side
/// by side are 2.67 wide per unit of height; a single slide is at most 1.78.
/// Spec: docs/superpowers/specs/2026-12-03-beamer-notes-pdf-design.md
/// shortcut: only notes on the right (Beamer's default); left/top/bottom
/// when a real deck needs them.
fn is_beamer_with_notes_on_the_right(creator: &str, width_pts: f32, height_pts: f32) -> bool {
    creator.contains("Beamer") && width_pts > 2.4 * height_pts
}

/// The top of a Beamer notes page is its frame title, date and a slide
/// miniature, not notes.
const BEAMER_NOTES_HEADER_FRACTION: f32 = 0.24;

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

/// Pdfium binds its bindings into a process-wide global exactly once, so
/// `bind_pdfium()` can only succeed the first time it's called — reuse the
/// same instance across every `render_pdf()` call instead of re-binding.
/// `get_or_init` (not a manual get/set check) matters here: it serializes
/// concurrent first callers so two threads can't both pass a "not yet bound"
/// check and race into the same FFI init, which segfaults instead of
/// panicking cleanly.
fn pdfium_instance() -> Result<&'static Pdfium, PipelineError> {
    static PDFIUM: OnceLock<Result<Pdfium, PipelineError>> = OnceLock::new();

    PDFIUM
        .get_or_init(bind_pdfium)
        .as_ref()
        .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))
}

/// Confirmed via a real macOS crash report (EXC_BAD_ACCESS inside
/// libpdfium.dylib) that two threads calling render_pdf() at the same time
/// segfaults the native library — "thread_safe" in pdfium-render only means
/// the Rust wrapper can be *moved* between threads safely, not that the
/// underlying C library tolerates concurrent calls. Every render_pdf() call
/// must serialize on this lock, not just the one-time bind.
static PDFIUM_CALL_LOCK: Mutex<()> = Mutex::new(());

pub fn render_pdf(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let _guard = PDFIUM_CALL_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let pdfium = pdfium_instance()?;

    let document = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;

    let creator = document
        .metadata()
        .get(PdfDocumentMetadataTagType::Creator)
        .map(|tag| tag.value().to_owned())
        .unwrap_or_default();
    let render_config = PdfRenderConfig::new()
        .set_target_width(1920)
        .set_maximum_height(1920);
    // the slide is half the page, so the page is drawn twice as wide
    let split_render_config = PdfRenderConfig::new()
        .set_target_width(3840)
        .set_maximum_height(1920);

    let mut slides = Vec::new();
    for page in document.pages().iter() {
        let (width, height) = (page.width().value, page.height().value);
        let split = is_beamer_with_notes_on_the_right(&creator, width, height);

        let bitmap = page
            .render_with_config(if split { &split_render_config } else { &render_config })
            .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;
        let mut image = bitmap
            .as_image()
            .map_err(|_| PipelineError::PdfRenderingFailed("bitmap-to-image failed".into()))?;
        let mut notes = None;
        if split {
            image = image.crop_imm(0, 0, image.width() / 2, image.height());
            let text = page
                .text()
                .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;
            let below_header = height * (1.0 - BEAMER_NOTES_HEADER_FRACTION);
            let body = text.inside_rect(PdfRect::new_from_values(0.0, width / 2.0, below_header, width));
            notes = Some(body.trim().replace("\r\n", "\n")).filter(|n| !n.is_empty());
        }

        // Fastest deflate: these PNGs only live in memory, and default-level
        // compression was most of the time a page took.
        let rgba = image.to_rgba8();
        let mut png_bytes = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(
            &mut png_bytes,
            image::codecs::png::CompressionType::Fast,
            image::codecs::png::FilterType::Adaptive,
        )
        .write_image(&rgba, rgba.width(), rgba.height(), image::ExtendedColorType::Rgba8)
        .map_err(|e| PipelineError::PdfRenderingFailed(e.to_string()))?;

        slides.push(Slide {
            content: SlideContent::Image { base64_png: STANDARD.encode(png_bytes) },
            notes,
            is_probably_notes_export: !split && is_portrait(width, height),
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
            assert!(slide.notes.is_none(), "an ordinary PDF carries no notes");
            match &slide.content {
                SlideContent::Image { base64_png } => assert!(!base64_png.is_empty()),
                SlideContent::Html { .. } | SlideContent::ImageFrames { .. } | SlideContent::Web { .. } => {
                    panic!("PDF slides must render as a single Image")
                }
            }
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn only_a_double_width_beamer_page_is_split() {
        let creator = "LaTeX with Beamer class";
        assert!(is_beamer_with_notes_on_the_right(creator, 907.09, 255.12), "two 16:9 slides");
        assert!(is_beamer_with_notes_on_the_right(creator, 727.0, 272.0), "two 4:3 slides");
        assert!(!is_beamer_with_notes_on_the_right(creator, 453.5, 255.12), "one 16:9 slide");
        assert!(!is_beamer_with_notes_on_the_right("Keynote", 907.09, 255.12), "not Beamer");
    }

    #[test]
    fn a_beamer_notes_page_shows_only_the_slide_and_reads_the_notes() {
        use printpdf::{BuiltinFont, Color, Point, Rgb};

        let dir = std::env::temp_dir().join(format!("presenter-kit-test-beamer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("beamer.pdf");
        let (w, h) = (907.09_f32, 255.12_f32);
        let mm = |pts: f32| Mm(pts * 0.352_778);
        let (doc, page, layer) = PdfDocument::new("beamer", mm(w), mm(h), "layer");
        let doc = doc.with_creator("LaTeX with Beamer class");
        let layer = doc.get_page(page).get_layer(layer);
        // the slide half is solid red
        layer.set_fill_color(Color::Rgb(Rgb::new(1.0, 0.0, 0.0, None)));
        let corner = |x: f32, y: f32| (Point::new(mm(x), mm(y)), false);
        layer.add_polygon(printpdf::Polygon {
            rings: vec![vec![corner(0.0, 0.0), corner(w / 2.0, 0.0), corner(w / 2.0, h), corner(0.0, h)]],
            mode: printpdf::path::PaintMode::Fill,
            winding_order: printpdf::path::WindingOrder::NonZero,
        });
        layer.set_fill_color(Color::Rgb(Rgb::new(0.0, 0.0, 0.0, None)));
        let font = doc.add_builtin_font(BuiltinFont::Helvetica).unwrap();
        layer.use_text("Frame title", 10.0, mm(w / 2.0 + 10.0), mm(h - 12.0), &font);
        layer.use_text("Say hello first", 10.0, mm(w / 2.0 + 10.0), mm(h / 2.0), &font);
        doc.save(&mut std::io::BufWriter::new(std::fs::File::create(&pdf_path).unwrap())).unwrap();

        let slides = render_pdf(&pdf_path).unwrap();

        assert_eq!(slides[0].notes.as_deref(), Some("Say hello first"));
        assert!(!slides[0].is_probably_notes_export);
        let SlideContent::Image { base64_png } = &slides[0].content else { panic!("PDF slides are images") };
        let image = image::load_from_memory(&STANDARD.decode(base64_png).unwrap()).unwrap().to_rgb8();
        assert_eq!(image.width(), 1920, "the slide half, at the usual slide width");
        let right_edge = image.get_pixel(image.width() - 2, image.height() / 2).0;
        assert_eq!(right_edge, [255, 0, 0], "nothing of the notes half on the slide");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_pdf_can_be_called_more_than_once_in_the_same_process() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-test-multi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("one-page.pdf");
        write_test_pdf(&pdf_path, &[(960.0, 540.0)]);

        let first = render_pdf(&pdf_path);
        let second = render_pdf(&pdf_path);

        assert!(first.is_ok(), "first render_pdf call should succeed: {:?}", first.err());
        assert!(second.is_ok(), "second render_pdf call should succeed: {:?}", second.err());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn render_pdf_survives_true_concurrent_calls_from_multiple_threads() {
        // Reproduces a real crash: a macOS crash report showed EXC_BAD_ACCESS
        // inside libpdfium.dylib itself when two threads called render_pdf()
        // at the same time. pdfium-render's "thread_safe" feature only
        // guarantees the wrapper can move between threads, not that the
        // underlying C library tolerates true concurrent calls.
        let dir = std::env::temp_dir().join(format!("presenter-kit-test-concurrent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf_path = dir.join("one-page.pdf");
        write_test_pdf(&pdf_path, &[(960.0, 540.0)]);

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let path = pdf_path.clone();
                std::thread::spawn(move || render_pdf(&path).is_ok())
            })
            .collect();

        let all_ok = handles.into_iter().all(|h| h.join().unwrap());
        assert!(all_ok, "every concurrent render_pdf() call should succeed without crashing");

        std::fs::remove_dir_all(&dir).ok();
    }
}
