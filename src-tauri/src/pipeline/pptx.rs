use crate::deck::{Slide, SlideContent};
use crate::pipeline::chart_overlay::extract_chart_overlays;
use crate::pipeline::notes::extract_notes;
use crate::pipeline::video_overlay::extract_video_overlays;
use crate::pipeline::PipelineError;
use pptx2html_core::{convert_file_with_options_metadata, get_info, ConversionOptions};
use std::path::Path;

pub fn render_pptx(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let info = get_info(path).map_err(|e| PipelineError::PptxConversionFailed(e.to_string()))?;
    let notes = extract_notes(path).unwrap_or_else(|_| vec![None; info.slide_count]);
    // A video/chart-overlay extraction failure degrades to no overlays for
    // that file (falls back to pptx2html-core's own poster image / inert
    // placeholder) rather than failing the whole file open — both are
    // enhancements, not required.
    let video_overlays = extract_video_overlays(path, info.width_px as f32, info.height_px as f32)
        .unwrap_or_else(|_| vec![Vec::new(); info.slide_count]);
    let chart_overlays = extract_chart_overlays(path, info.width_px as f32, info.height_px as f32)
        .unwrap_or_else(|_| vec![Vec::new(); info.slide_count]);

    let mut slides = Vec::with_capacity(info.slide_count);
    for i in 0..info.slide_count {
        let opts = ConversionOptions {
            // slide_indices is 1-based.
            slide_indices: Some(vec![i + 1]),
            ..Default::default()
        };
        let result = convert_file_with_options_metadata(path, &opts)
            .map_err(|e| PipelineError::PptxConversionFailed(format!("slide {i}: {e}")))?;

        slides.push(Slide {
            content: SlideContent::Html { markup: result.html },
            notes: notes.get(i).cloned().flatten(),
            is_probably_notes_export: false,
            overlays: video_overlays
                .get(i)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .chain(chart_overlays.get(i).cloned().unwrap_or_default())
                .collect(),
        });
    }

    Ok(slides)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.pptx")
    }

    #[test]
    fn renders_one_slide_per_pptx_slide_with_non_empty_html() {
        let slides = render_pptx(&fixture_path()).expect("render_pptx should succeed");

        assert!(!slides.is_empty(), "expected at least one slide from sample.pptx");
        for slide in &slides {
            match &slide.content {
                SlideContent::Html { markup } => {
                    assert!(!markup.trim().is_empty(), "slide HTML must not be empty")
                }
                SlideContent::Image { .. } => panic!("pptx slides must render as Html, not Image"),
            }
            assert!(!slide.is_probably_notes_export, "pptx slides are never flagged as notes-export");
        }
    }
}
