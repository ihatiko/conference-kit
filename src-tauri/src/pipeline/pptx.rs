use crate::deck::{Slide, SlideContent};
use crate::pipeline::chart_overlay::extract_chart_overlays;
use crate::pipeline::notes::extract_notes;
use crate::pipeline::video_overlay::extract_video_overlays;
use crate::pipeline::PipelineError;
use pptx2html_core::{convert_bytes_with_options_metadata, get_info_from_bytes, ConversionOptions};
use std::path::Path;

pub fn render_pptx(path: &Path) -> Result<Vec<Slide>, PipelineError> {
    let bytes = std::fs::read(path)?;
    let info = get_info_from_bytes(&bytes).map_err(|e| PipelineError::PptxConversionFailed(e.to_string()))?;
    let notes = extract_notes(path).unwrap_or_else(|_| vec![None; info.slide_count]);
    // A video/chart-overlay extraction failure degrades to no overlays for
    // that file (falls back to pptx2html-core's own poster image / inert
    // placeholder) rather than failing the whole file open — both are
    // enhancements, not required.
    #[allow(clippy::cast_possible_truncation, reason = "a slide's size in pixels fits an f32")]
    let (width_px, height_px) = (info.width_px as f32, info.height_px as f32);
    let video_overlays = extract_video_overlays(path, width_px, height_px)
        .unwrap_or_else(|_| vec![Vec::new(); info.slide_count]);
    let chart_overlays = extract_chart_overlays(path, width_px, height_px)
        .unwrap_or_else(|_| vec![Vec::new(); info.slide_count]);

    // pptx2html-core renders one slide per call but parses the whole package
    // each time (its parse-once API is crate-private), so the slides are
    // converted side by side across cores from one read of the file.
    let indices: Vec<usize> = (0..info.slide_count).collect();
    let converted = crate::pipeline::in_parallel(&indices, |&i| {
        // slide_indices is 1-based.
        let opts = ConversionOptions { slide_indices: Some(vec![i + 1]), ..Default::default() };
        convert_bytes_with_options_metadata(&bytes, &opts)
            .map_err(|e| PipelineError::PptxConversionFailed(format!("slide {i}: {e}")))
    });

    converted
        .into_iter()
        .enumerate()
        .map(|(i, result)| {
            Ok(Slide {
                content: SlideContent::Html {
                    markup: strip_global_style_leaks(&strip_diagnostics_script(&result?.html)),
                },
                notes: notes.get(i).cloned().flatten(),
                is_probably_notes_export: false,
                overlays: video_overlays
                    .get(i)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .chain(chart_overlays.get(i).cloned().unwrap_or_default())
                    .collect(),
            })
        })
        .collect()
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

// THE root cause of the "pptx opens, background goes white; PDF never
// does" bug: pptx2html-core's markup is a full mini-document, complete
// with its own `<style>` block — and that block's very first two rules
// are `* { margin: 0; padding: 0; box-sizing: border-box; }` and
// `body { background: #f0f0f0; font-family: 'Calibri', ...; }`. The app
// inserts this markup via `container.innerHTML = ...` (src/shared/
// render-slide.ts), and a <style> tag takes effect on the *whole
// document* regardless of where in the DOM it physically ends up — so
// every pptx slide rendered (current, next, and every thumbnail) was
// injecting a rule that repaints our own dark theme's <body> background
// light gray, permanently, until something else happened to reset it.
// None of this is visible from a plain-CSS read of our own stylesheet,
// which is why it took this long to find: the leak originates entirely
// inside third-party markup we don't control the source of.
//
// The rest of that <style> block (`.pptx-container`, `.shape`,
// `.text-body`, the `.chart-*` family, etc.) is load-bearing for the
// pptx content's own internal layout and must survive — only these two
// globally-scoped reset rules get removed, leaving everything else
// intact. Matched by requiring a leading newline immediately before the
// selector, so `.text-body { ... }` (which also contains the substring
// "body {") is never mistaken for the bare `body { ... }` rule.
fn strip_global_style_leaks(html: &str) -> String {
    let mut result = html.to_string();
    for needle in ["\n* {", "\nbody {"] {
        let Some(needle_start) = result.find(needle) else { continue };
        let rule_start = needle_start + 1; // keep the leading newline itself
        let Some(brace_open_rel) = result[rule_start..].find('{') else { continue };
        let brace_open = rule_start + brace_open_rel;
        let Some(brace_close_rel) = result[brace_open..].find('}') else { continue };
        let brace_close = brace_open + brace_close_rel + 1;
        result.replace_range(rule_start..brace_close, "");
    }
    result
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "rust-testing: every test returns Result, even one with nothing to propagate")]
mod tests {
    use super::*;

    #[test]
    fn test_strip_global_style_leaks_removes_the_star_and_body_reset_rules() -> Result<(), Box<dyn std::error::Error>> {
        let html = concat!(
            "<style>\n",
            "* { margin: 0; padding: 0; box-sizing: border-box; }\n",
            "body { background: #f0f0f0; font-family: 'Calibri', 'Malgun Gothic', sans-serif; }\n",
            ".pptx-container { display: flex; }\n",
            "</style>",
        );

        let stripped = strip_global_style_leaks(html);

        assert!(!stripped.contains("background: #f0f0f0"), "the leaking body background rule must be gone");
        assert!(!stripped.contains("box-sizing: border-box"), "the leaking universal reset rule must be gone");
        assert!(stripped.contains(".pptx-container { display: flex; }"), "unrelated rules must survive untouched");
        Ok(())
    }

    #[test]
    fn test_strip_global_style_leaks_does_not_touch_text_body_rules() -> Result<(), Box<dyn std::error::Error>> {
        let html = concat!(
            "<style>\n",
            ".text-body {\n",
            "  width: 100%;\n",
            "}\n",
            "</style>",
        );

        assert_eq!(
            strip_global_style_leaks(html), html,
            ".text-body must never be mistaken for the bare `body` selector"
        );
        Ok(())
    }

    #[test]
    fn test_strip_global_style_leaks_is_a_no_op_when_absent() -> Result<(), Box<dyn std::error::Error>> {
        let html = "<style>.foo { color: red; }</style>";

        assert_eq!(strip_global_style_leaks(html), html);
        Ok(())
    }

    fn fixture_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sample.pptx")
    }

    #[test]
    fn test_strip_diagnostics_script_removes_it_and_nothing_else() -> Result<(), Box<dyn std::error::Error>> {
        let html = concat!(
            "<div>before</div>",
            "<script type=\"application/json\" id=\"pptx2html-diagnostics\">",
            "[{\"code\":\"OOXML_PART_UNSUPPORTED\"}]",
            "</script>",
            "<div>after</div>",
        );

        let stripped = strip_diagnostics_script(html);

        assert_eq!(stripped, "<div>before</div><div>after</div>");
        Ok(())
    }

    #[test]
    fn test_strip_diagnostics_script_is_a_no_op_when_absent() -> Result<(), Box<dyn std::error::Error>> {
        let html = "<div>no diagnostics here</div>";

        assert_eq!(strip_diagnostics_script(html), html);
        Ok(())
    }

    #[test]
    fn test_render_pptx_renders_one_slide_per_pptx_slide_with_non_empty_html() -> Result<(), Box<dyn std::error::Error>> {
        let slides = render_pptx(&fixture_path())?;

        assert!(!slides.is_empty(), "expected at least one slide from sample.pptx");
        for slide in &slides {
            match &slide.content {
                SlideContent::Html { markup } => {
                    assert!(!markup.trim().is_empty(), "slide HTML must not be empty");
                    assert!(
                        !markup.contains("pptx2html-diagnostics"),
                        "the inert diagnostics script must never reach app-rendered markup"
                    );
                    assert!(
                        !markup.contains("\nbody {") && !markup.contains("\n* {"),
                        "the leaking global `*`/`body` reset rules must never reach app-rendered markup"
                    );
                }
                SlideContent::Image { .. } | SlideContent::ImageFrames { .. } | SlideContent::Web { .. } => {
                    return Err("pptx slides must render as Html, not as images".into())
                }
            }
            assert!(!slide.is_probably_notes_export, "pptx slides are never flagged as notes-export");
        }
        Ok(())
    }
}
