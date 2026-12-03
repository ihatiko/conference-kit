use crate::deck::{Overlay, OverlayContent};
use crate::pipeline::chart_render::{render_chart_png, ChartKind, ChartSpec, ChartStyle};
use crate::pipeline::video_overlay::{read_zip_entry_string, rel_target, slide_rel_ids, slide_size_emu};
use crate::pipeline::PipelineError;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::path::Path;

struct ChartShape {
    rel_id: String,
    x_emu: f32,
    y_emu: f32,
    cx_emu: f32,
    cy_emu: f32,
}

/// Finds every `<p:graphicFrame>` shape whose graphicData is a chart
/// reference (`<c:chart r:id="...">`), with its `<p:xfrm>` position/size.
/// (`graphicFrame` uses `p:xfrm` directly, unlike `p:pic`'s `p:spPr>a:xfrm`.)
fn chart_shapes(slide_xml: &str) -> Vec<ChartShape> {
    let mut reader = Reader::from_str(slide_xml);
    reader.config_mut().trim_text(true);
    let mut shapes = Vec::new();
    let mut in_frame = false;
    let mut rel_id: Option<String> = None;
    let mut off: Option<(f32, f32)> = None;
    let mut ext: Option<(f32, f32)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"p:graphicFrame" => {
                in_frame = true;
                rel_id = None;
                off = None;
                ext = None;
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"p:graphicFrame" => {
                if let (Some(rid), Some((x, y)), Some((cx, cy))) = (rel_id.take(), off, ext) {
                    shapes.push(ChartShape { rel_id: rid, x_emu: x, y_emu: y, cx_emu: cx, cy_emu: cy });
                }
                in_frame = false;
            }
            Ok(Event::Empty(e)) if in_frame && e.name().as_ref() == b"c:chart" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:id" {
                        rel_id = Some(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Empty(e)) if in_frame && e.name().as_ref() == b"a:off" => {
                off = read_xy(&e);
            }
            Ok(Event::Empty(e)) if in_frame && e.name().as_ref() == b"a:ext" => {
                ext = read_cxcy(&e);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    shapes
}

fn read_xy(e: &BytesStart) -> Option<(f32, f32)> {
    let mut x = None;
    let mut y = None;
    for attr in e.attributes().flatten() {
        match attr.key.as_ref() {
            b"x" => x = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            b"y" => y = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            _ => {}
        }
    }
    Some((x?, y?))
}

fn read_cxcy(e: &BytesStart) -> Option<(f32, f32)> {
    let mut cx = None;
    let mut cy = None;
    for attr in e.attributes().flatten() {
        match attr.key.as_ref() {
            b"cx" => cx = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            b"cy" => cy = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
            _ => {}
        }
    }
    Some((cx?, cy?))
}

/// Extracts (category, value) pairs from a `<c:barChart>`'s first `<c:ser>`.
/// Only single-series bar charts are supported in v1 — anything else
/// (pie, line, multi-series, or an unrecognized chart element) returns
/// `None` and the slide keeps `pptx2html-core`'s existing placeholder.
fn bar_chart_series(chart_xml: &str) -> Option<(Vec<String>, Vec<f64>)> {
    let mut reader = Reader::from_str(chart_xml);
    reader.config_mut().trim_text(true);
    let mut categories = Vec::new();
    let mut values = Vec::new();
    let mut in_bar_chart = false;
    let mut in_cat = false;
    let mut in_val = false;
    let mut series_count = 0;
    let mut current_text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"c:barChart" => in_bar_chart = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"c:barChart" => in_bar_chart = false,
            Ok(Event::Start(e)) if in_bar_chart && e.name().as_ref() == b"c:ser" => {
                series_count += 1;
                if series_count > 1 {
                    return None;
                }
            }
            Ok(Event::Start(e)) if in_bar_chart && e.name().as_ref() == b"c:cat" => in_cat = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"c:cat" => in_cat = false,
            Ok(Event::Start(e)) if in_bar_chart && e.name().as_ref() == b"c:val" => in_val = true,
            Ok(Event::End(e)) if e.name().as_ref() == b"c:val" => in_val = false,
            Ok(Event::Start(e)) if e.name().as_ref() == b"c:v" => current_text.clear(),
            Ok(Event::Text(t)) => current_text.push_str(&t.unescape().unwrap_or_default()),
            Ok(Event::End(e)) if e.name().as_ref() == b"c:v" => {
                if in_cat {
                    categories.push(current_text.clone());
                } else if in_val {
                    if let Ok(v) = current_text.parse::<f64>() {
                        values.push(v);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }

    if categories.is_empty() || categories.len() != values.len() {
        return None;
    }
    Some((categories, values))
}

fn render_bar_chart_png(categories: Vec<String>, values: Vec<f64>, width_px: u32, height_px: u32) -> Option<Vec<u8>> {
    let spec = ChartSpec {
        kind: ChartKind::Bar,
        categories,
        series: vec![(String::new(), values)],
        style: ChartStyle::default(),
    };
    render_chart_png(&spec, width_px, height_px).ok()
}

/// A length in whole pixels: the fraction is dropped and a negative or NaN
/// length is 0, as `as` does.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "dropping the fraction and clamping at 0 is the point")]
const fn whole_px(len: f32) -> u32 {
    len as u32
}

pub fn extract_chart_overlays(
    path: &Path,
    canvas_width_px: f32,
    canvas_height_px: f32,
) -> Result<Vec<Vec<Overlay>>, PipelineError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PipelineError::PptxConversionFailed(format!("not a valid pptx zip: {e}")))?;

    let presentation_xml = read_zip_entry_string(&mut archive, "ppt/presentation.xml")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing ppt/presentation.xml".into()))?;
    let presentation_rels = read_zip_entry_string(&mut archive, "ppt/_rels/presentation.xml.rels")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing presentation.xml.rels".into()))?;
    let (slide_width_emu, slide_height_emu) = slide_size_emu(&presentation_xml)
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing p:sldSz".into()))?;
    let px_per_emu_x = canvas_width_px / slide_width_emu;
    let px_per_emu_y = canvas_height_px / slide_height_emu;

    let mut all_overlays = Vec::new();
    for rel_id in slide_rel_ids(&presentation_xml) {
        let Some(slide_target) = rel_target(&presentation_rels, &rel_id) else {
            all_overlays.push(Vec::new());
            continue;
        };
        let slide_file_name = slide_target.rsplit('/').next().unwrap_or(&slide_target).to_string();
        let slide_path = format!("ppt/slides/{slide_file_name}");
        let slide_rels_path = format!("ppt/slides/_rels/{slide_file_name}.rels");

        let (Some(slide_xml), Some(slide_rels)) = (
            read_zip_entry_string(&mut archive, &slide_path),
            read_zip_entry_string(&mut archive, &slide_rels_path),
        ) else {
            all_overlays.push(Vec::new());
            continue;
        };

        let mut slide_overlays = Vec::new();
        for shape in chart_shapes(&slide_xml) {
            let Some(chart_target) = rel_target(&slide_rels, &shape.rel_id) else { continue };
            let chart_file_name = chart_target.rsplit('/').next().unwrap_or(&chart_target);
            let chart_path = format!("ppt/charts/{chart_file_name}");
            let Some(chart_xml) = read_zip_entry_string(&mut archive, &chart_path) else { continue };

            let Some((categories, values)) = bar_chart_series(&chart_xml) else { continue };
            let width_px = whole_px(shape.cx_emu * px_per_emu_x);
            let height_px = whole_px(shape.cy_emu * px_per_emu_y);
            let Some(png_bytes) = render_bar_chart_png(categories, values, width_px.max(1), height_px.max(1)) else { continue };

            slide_overlays.push(Overlay {
                x_px: shape.x_emu * px_per_emu_x,
                y_px: shape.y_emu * px_per_emu_y,
                width_px: (shape.cx_emu * px_per_emu_x).trunc().max(0.0),
                height_px: (shape.cy_emu * px_per_emu_y).trunc().max(0.0),
                content: OverlayContent::Chart {
                    base64_png: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &png_bytes),
                },
            });
        }
        all_overlays.push(slide_overlays);
    }

    Ok(all_overlays)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::FileOptions;

    /// One slide with a `<p:graphicFrame>` chart shape referencing
    /// `ppt/charts/chart1.xml`, a minimal single-series `c:barChart` with
    /// three categories. Position/size EMU and deck `<p:sldSz>` match
    /// Task 7's fixture exactly, so the same expected px values apply.
    fn write_test_pptx(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let file = std::fs::File::create(path)?;
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts)?;
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
            <p:sldSz cx="9144000" cy="5143500"/>
        </p:presentation>"#)?;

        zip.start_file("ppt/_rels/presentation.xml.rels", opts)?;
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
        </Relationships>"#)?;

        zip.start_file("ppt/slides/slide1.xml", opts)?;
        zip.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <p:cSld><p:spTree>
                <p:graphicFrame>
                    <p:xfrm><a:off x="914400" y="457200"/><a:ext cx="3657600" cy="2057400"/></p:xfrm>
                    <a:graphic><a:graphicData><c:chart r:id="rId1"/></a:graphicData></a:graphic>
                </p:graphicFrame>
            </p:spTree></p:cSld>
        </p:sld>"#)?;

        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts)?;
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
        </Relationships>"#)?;

        zip.start_file("ppt/charts/chart1.xml", opts)?;
        zip.write_all(br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart><c:plotArea><c:barChart><c:ser>
                <c:cat><c:strCache>
                    <c:pt idx="0"><c:v>Q1</c:v></c:pt>
                    <c:pt idx="1"><c:v>Q2</c:v></c:pt>
                    <c:pt idx="2"><c:v>Q3</c:v></c:pt>
                </c:strCache></c:cat>
                <c:val><c:numCache>
                    <c:pt idx="0"><c:v>10</c:v></c:pt>
                    <c:pt idx="1"><c:v>25</c:v></c:pt>
                    <c:pt idx="2"><c:v>17</c:v></c:pt>
                </c:numCache></c:val>
            </c:ser></c:barChart></c:plotArea></c:chart>
        </c:chartSpace>"#)?;

        zip.finish()?;
        Ok(())
    }

    #[test]
    fn test_extract_chart_overlays_renders_a_bar_chart_from_its_underlying_data() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("presenter-kit-chart-overlay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("test.pptx");
        write_test_pptx(&path)?;

        let overlays = extract_chart_overlays(&path, 960.0, 540.0)?;

        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].len(), 1, "slide 1 has exactly one chart shape");
        match &overlays[0][0].content {
            OverlayContent::Chart { base64_png } => {
                let decoded = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, base64_png)?;
                // A real PNG starts with this 8-byte signature.
                assert_eq!(&decoded[0..8], &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
            }
            OverlayContent::Video { .. } => return Err("expected a Chart overlay, got Video".into()),
        }
        assert!((overlays[0][0].x_px - 96.0).abs() < 0.01, "x_px was {}", overlays[0][0].x_px);
        assert!((overlays[0][0].y_px - 48.0).abs() < 0.01, "y_px was {}", overlays[0][0].y_px);

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_extract_chart_overlays_yields_no_overlay_for_a_non_bar_chart() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("presenter-kit-chart-overlay-test-pie-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("test.pptx");

        let file = std::fs::File::create(&path)?;
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts)?;
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
            <p:sldSz cx="9144000" cy="5143500"/>
        </p:presentation>"#)?;

        zip.start_file("ppt/_rels/presentation.xml.rels", opts)?;
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
        </Relationships>"#)?;

        zip.start_file("ppt/slides/slide1.xml", opts)?;
        zip.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <p:cSld><p:spTree>
                <p:graphicFrame>
                    <p:xfrm><a:off x="914400" y="457200"/><a:ext cx="3657600" cy="2057400"/></p:xfrm>
                    <a:graphic><a:graphicData><c:chart r:id="rId1"/></a:graphicData></a:graphic>
                </p:graphicFrame>
            </p:spTree></p:cSld>
        </p:sld>"#)?;

        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts)?;
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
        </Relationships>"#)?;

        zip.start_file("ppt/charts/chart1.xml", opts)?;
        zip.write_all(br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart><c:plotArea><c:pieChart><c:ser>
                <c:cat><c:strCache>
                    <c:pt idx="0"><c:v>A</c:v></c:pt>
                </c:strCache></c:cat>
                <c:val><c:numCache>
                    <c:pt idx="0"><c:v>10</c:v></c:pt>
                </c:numCache></c:val>
            </c:ser></c:pieChart></c:plotArea></c:chart>
        </c:chartSpace>"#)?;

        zip.finish()?;

        let overlays = extract_chart_overlays(&path, 960.0, 540.0)?;
        assert_eq!(overlays.len(), 1);
        assert!(overlays[0].is_empty(), "a pie chart is out of v1 scope, expected no chart overlay, got {} overlays", overlays[0].len());

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn test_bar_chart_series_rejects_a_multi_series_chart_rather_than_flattening_it() -> Result<(), Box<dyn std::error::Error>> {
        let chart_xml = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart><c:plotArea><c:barChart>
                <c:ser>
                    <c:cat><c:strCache>
                        <c:pt idx="0"><c:v>Q1</c:v></c:pt>
                        <c:pt idx="1"><c:v>Q2</c:v></c:pt>
                    </c:strCache></c:cat>
                    <c:val><c:numCache>
                        <c:pt idx="0"><c:v>10</c:v></c:pt>
                        <c:pt idx="1"><c:v>25</c:v></c:pt>
                    </c:numCache></c:val>
                </c:ser>
                <c:ser>
                    <c:cat><c:strCache>
                        <c:pt idx="0"><c:v>Q1</c:v></c:pt>
                        <c:pt idx="1"><c:v>Q2</c:v></c:pt>
                    </c:strCache></c:cat>
                    <c:val><c:numCache>
                        <c:pt idx="0"><c:v>5</c:v></c:pt>
                        <c:pt idx="1"><c:v>8</c:v></c:pt>
                    </c:numCache></c:val>
                </c:ser>
            </c:barChart></c:plotArea></c:chart>
        </c:chartSpace>"#;

        let series = bar_chart_series(std::str::from_utf8(chart_xml)?);
        assert!(
            series.is_none(),
            "a second <c:ser> must reject the chart, not flatten both series' data together: {series:?}"
        );
        Ok(())
    }
}
