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
            content: SlideContent::Html { markup: strip_diagnostics_script(&result.html) },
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

// pptx2html-core embeds a `<script type="application/json"
// id="pptx2html-diagnostics">` full of its own conversion warnings
// (unsupported OOXML parts, etc.) directly in every slide's HTML — inert
// data our app never reads anywhere, but real-world size on a production
// deck measured up to ~650KB *per slide*, dwarfing the actual visible
// content and the dominant contributor to a 61.7MB thumbnail-rail payload
// across a 67-slide deck. Stripped here, at the one place all rendering
// (current/next preview, thumbnails, audience fullscreen) draws from.
fn strip_diagnostics_script(html: &str) -> String {
    const OPEN_TAG: &str = "<script type=\"application/json\" id=\"pptx2html-diagnostics\">";
    let Some(start) = html.find(OPEN_TAG) else {
        return html.to_string();
    };
    let Some(close_rel) = html[start..].find("</script>") else {
        return html.to_string();
    };
    let end = start + close_rel + "</script>".len();
    let mut result = String::with_capacity(html.len() - (end - start));
    result.push_str(&html[..start]);
    result.push_str(&html[end..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.pptx")
    }

    #[test]
    fn strip_diagnostics_script_removes_it_and_nothing_else() {
        let html = concat!(
            "<div>before</div>",
            "<script type=\"application/json\" id=\"pptx2html-diagnostics\">",
            "[{\"code\":\"OOXML_PART_UNSUPPORTED\"}]",
            "</script>",
            "<div>after</div>",
        );

        let stripped = strip_diagnostics_script(html);

        assert_eq!(stripped, "<div>before</div><div>after</div>");
    }

    #[test]
    fn strip_diagnostics_script_is_a_no_op_when_absent() {
        let html = "<div>no diagnostics here</div>";

        assert_eq!(strip_diagnostics_script(html), html);
    }

    #[test]
    fn renders_one_slide_per_pptx_slide_with_non_empty_html() {
        let slides = render_pptx(&fixture_path()).expect("render_pptx should succeed");

        assert!(!slides.is_empty(), "expected at least one slide from sample.pptx");
        for slide in &slides {
            match &slide.content {
                SlideContent::Html { markup } => {
                    assert!(!markup.trim().is_empty(), "slide HTML must not be empty");
                    assert!(
                        !markup.contains("pptx2html-diagnostics"),
                        "the inert diagnostics script must never reach app-rendered markup"
                    );
                }
                SlideContent::Image { .. } => panic!("pptx slides must render as Html, not Image"),
            }
            assert!(!slide.is_probably_notes_export, "pptx slides are never flagged as notes-export");
        }
    }
}
