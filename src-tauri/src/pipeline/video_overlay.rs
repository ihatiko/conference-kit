use crate::deck::{Overlay, OverlayContent};
use crate::pipeline::PipelineError;
use base64::{engine::general_purpose::STANDARD, Engine};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::io::Read;
use std::path::Path;

pub(crate) fn read_zip_entry(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf).ok()?;
    Some(buf)
}

pub(crate) fn read_zip_entry_string(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    read_zip_entry(archive, name).and_then(|bytes| String::from_utf8(bytes).ok())
}

/// Reuses the same relationship-chasing shape as `notes::slide_rel_ids` /
/// `notes::rel_target` (Task 5) — duplicated here rather than shared because
/// the two modules read different attributes off the same generic
/// `<Relationship>` element shape, and sharing would need a more general
/// parser than either module needs on its own. `pub(crate)` (not private):
/// Task 8's `chart_overlay.rs` reuses this and the three functions below
/// instead of duplicating them a third time.
pub(crate) fn slide_rel_ids(presentation_xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(presentation_xml);
    reader.config_mut().trim_text(true);
    let mut ids = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"p:sldId" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:id" {
                        ids.push(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    ids
}

pub(crate) fn rel_target(rels_xml: &str, rel_id: &str) -> Option<String> {
    let mut reader = Reader::from_str(rels_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"Relationship" => {
                let mut id = None;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"Id" => id = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        b"Target" => target = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        _ => {}
                    }
                }
                if id.as_deref() == Some(rel_id) {
                    return target;
                }
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

pub(crate) fn slide_size_emu(presentation_xml: &str) -> Option<(f32, f32)> {
    let mut reader = Reader::from_str(presentation_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"p:sldSz" => {
                let mut cx = None;
                let mut cy = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"cx" => cx = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
                        b"cy" => cy = std::str::from_utf8(&attr.value).ok()?.parse::<f32>().ok(),
                        _ => {}
                    }
                }
                return Some((cx?, cy?));
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

struct VideoShape {
    rel_id: String,
    x_emu: f32,
    y_emu: f32,
    cx_emu: f32,
    cy_emu: f32,
}

/// Finds every `<p:pic>` shape in a slide's XML that references a video via
/// `<a:videoFile r:link="...">`, with its `<a:xfrm>` position/size. Verified
/// against a real Keynote-exported pptx (`spike/pptx2html-spike/fixtures/EmbeddedVideo.pptx`):
/// real slide XML nests `a:videoFile` inside `p:nvPicPr/p:nvPr` and `a:off`/`a:ext`
/// inside `p:spPr/a:xfrm`, both scoped under the same `p:pic`, matching this
/// flat-scan-within-`p:pic` approach even though real files add sibling
/// elements (`blipFill`, `prstGeom`, `extLst`) this scan simply ignores.
fn video_shapes(slide_xml: &str) -> Vec<VideoShape> {
    let mut reader = Reader::from_str(slide_xml);
    reader.config_mut().trim_text(true);
    let mut shapes = Vec::new();
    let mut in_pic = false;
    let mut rel_id: Option<String> = None;
    let mut off: Option<(f32, f32)> = None;
    let mut ext: Option<(f32, f32)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"p:pic" => {
                in_pic = true;
                rel_id = None;
                off = None;
                ext = None;
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"p:pic" => {
                if let (Some(rid), Some((x, y)), Some((cx, cy))) = (rel_id.take(), off, ext) {
                    shapes.push(VideoShape { rel_id: rid, x_emu: x, y_emu: y, cx_emu: cx, cy_emu: cy });
                }
                in_pic = false;
            }
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if in_pic && e.name().as_ref() == b"a:videoFile" => {
                for attr in e.attributes().flatten() {
                    if attr.key.as_ref() == b"r:link" {
                        rel_id = Some(String::from_utf8_lossy(&attr.value).into_owned());
                    }
                }
            }
            Ok(Event::Empty(e)) if in_pic && e.name().as_ref() == b"a:off" => {
                off = read_xy(&e);
            }
            Ok(Event::Empty(e)) if in_pic && e.name().as_ref() == b"a:ext" => {
                ext = read_cxcy(&e);
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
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

fn mime_for_extension(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// `canvas_width_px`/`canvas_height_px` are the deck's rendered size in
/// pixels — `pptx2html-core::get_info(path)` already computes these (Task 6
/// calls it in `render_pptx`), so the caller passes them in rather than this
/// function recomputing them a second way. Dividing by the EMU size from
/// `<p:sldSz>` gives the exact px-per-EMU scale `pptx2html-core` itself used.
pub fn extract_video_overlays(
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
    let (slide_w_emu, slide_h_emu) = slide_size_emu(&presentation_xml)
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing p:sldSz".into()))?;
    let px_per_emu_x = canvas_width_px / slide_w_emu;
    let px_per_emu_y = canvas_height_px / slide_h_emu;

    let mut all_overlays = Vec::new();
    for rel_id in slide_rel_ids(&presentation_xml) {
        let slide_target = match rel_target(&presentation_rels, &rel_id) {
            Some(t) => t,
            None => {
                all_overlays.push(Vec::new());
                continue;
            }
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
        for shape in video_shapes(&slide_xml) {
            let Some(media_target) = rel_target(&slide_rels, &shape.rel_id) else { continue };
            // media_target looks like "../media/media1.mp4", relative to ppt/slides/.
            let media_file_name = media_target.rsplit('/').next().unwrap_or(&media_target);
            let media_path = format!("ppt/media/{media_file_name}");
            let Some(media_bytes) = read_zip_entry(&mut archive, &media_path) else { continue };

            slide_overlays.push(Overlay {
                x_px: shape.x_emu * px_per_emu_x,
                y_px: shape.y_emu * px_per_emu_y,
                width_px: shape.cx_emu * px_per_emu_x,
                height_px: shape.cy_emu * px_per_emu_y,
                content: OverlayContent::Video {
                    mime: mime_for_extension(media_file_name).to_string(),
                    base64_data: STANDARD.encode(&media_bytes),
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

    /// A minimal two-slide pptx: slide 1 has no media, slide 2 has one
    /// `<p:pic>` shape whose `<a:videoFile r:link="rId2">` points at a
    /// relationship resolving to `../media/media1.mp4`, positioned at
    /// EMU (914400, 457200) with size (3657600, 2057400) — i.e. 1in, 0.5in
    /// offset, 4in x 2.25in size. The deck's `<p:sldSz>` is 9144000 x
    /// 5143500 EMU (standard 16:9 slide), and `get_info`-equivalent px
    /// canvas size used for the EMU->px scale is fixed at 960x540 for this
    /// test (px_per_emu = 960 / 9144000).
    fn write_test_pptx(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts).unwrap();
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst>
            <p:sldSz cx="9144000" cy="5143500"/>
        </p:presentation>"#).unwrap();

        zip.start_file("ppt/_rels/presentation.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide1.xml", opts).unwrap();
        zip.write_all(b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>").unwrap();
        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide2.xml", opts).unwrap();
        zip.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:cSld><p:spTree>
                <p:pic>
                    <p:nvPicPr><p:nvPr><a:videoFile r:link="rId2"/></p:nvPr></p:nvPicPr>
                    <p:spPr><a:xfrm><a:off x="914400" y="457200"/><a:ext cx="3657600" cy="2057400"/></a:xfrm></p:spPr>
                </p:pic>
            </p:spTree></p:cSld>
        </p:sld>"#).unwrap();

        zip.start_file("ppt/slides/_rels/slide2.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/video" Target="../media/media1.mp4"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/media/media1.mp4", opts).unwrap();
        zip.write_all(b"fake-mp4-bytes-for-test").unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn places_a_video_overlay_only_on_the_slide_that_has_one() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-video-overlay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.pptx");
        write_test_pptx(&path);

        let overlays = extract_video_overlays(&path, 960.0, 540.0).expect("extract_video_overlays should succeed");

        assert_eq!(overlays.len(), 2);
        assert!(overlays[0].is_empty(), "slide 1 has no media, expected no overlays");
        assert_eq!(overlays[1].len(), 1, "slide 2 has exactly one video shape");

        let overlay = &overlays[1];
        match &overlay[0].content {
            OverlayContent::Video { mime, base64_data } => {
                assert_eq!(mime, "video/mp4");
                let decoded = STANDARD.decode(base64_data).unwrap();
                assert_eq!(decoded, b"fake-mp4-bytes-for-test");
            }
            OverlayContent::Chart { .. } => panic!("expected a Video overlay, got Chart"),
        }

        // EMU (914400, 457200) at scale 960/9144000 px-per-emu -> (96.0, 48.0);
        // EMU size (3657600, 2057400) at the same scale -> (384.0, 216.0).
        assert!((overlay[0].x_px - 96.0).abs() < 0.01, "x_px was {}", overlay[0].x_px);
        assert!((overlay[0].y_px - 48.0).abs() < 0.01, "y_px was {}", overlay[0].y_px);
        assert!((overlay[0].width_px - 384.0).abs() < 0.01, "width_px was {}", overlay[0].width_px);
        assert!((overlay[0].height_px - 216.0).abs() < 0.01, "height_px was {}", overlay[0].height_px);

        std::fs::remove_dir_all(&dir).ok();
    }
}
