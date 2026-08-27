use crate::pipeline::PipelineError;
use quick_xml::events::Event;
use quick_xml::Reader;
use std::io::Read;
use std::path::Path;

fn read_zip_entry(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let mut entry = archive.by_name(name).ok()?;
    let mut buf = String::new();
    entry.read_to_string(&mut buf).ok()?;
    Some(buf)
}

/// Returns slide relationship IDs in presentation order, e.g. ["rId1", "rId2"].
fn slide_rel_ids(presentation_xml: &str) -> Vec<String> {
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

/// Maps a relationship ID (e.g. "rId1") to its Target path, from a `.rels` file.
fn rel_target(rels_xml: &str, rel_id: &str) -> Option<String> {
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

fn notes_slide_path(rels_xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(rels_xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().as_ref() == b"Relationship" => {
                let mut is_notes = false;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.as_ref() {
                        b"Type" if attr.value.ends_with(b"notesSlide") => is_notes = true,
                        b"Target" => target = Some(String::from_utf8_lossy(&attr.value).into_owned()),
                        _ => {}
                    }
                }
                if is_notes {
                    return target;
                }
            }
            Ok(Event::Eof) => return None,
            Err(_) => return None,
            _ => {}
        }
    }
}

fn extract_text_runs(notes_xml: &str) -> String {
    // No trim_text here: whitespace inside <a:t> is significant and must
    // survive verbatim across concatenated runs (e.g. a trailing space
    // before the next <a:r>).
    //
    // A notes page's shape tree isn't just the notes text: PowerPoint also
    // puts a slide-image placeholder there, and a slide-number/date/footer
    // placeholder whose <a:fld> caches its rendered value as plain <a:t>
    // text (e.g. literally "24"). Only the shape marked `<p:ph type="body"`
    // is the actual notes text box — everything else must be skipped, or a
    // slide with no real notes but a visible page number reads as "has
    // notes".
    let mut reader = Reader::from_str(notes_xml);
    let mut text = String::new();
    let mut in_run_text = false;
    let mut in_shape = false;
    let mut shape_is_notes_body = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if e.name().as_ref() == b"p:sp" => {
                in_shape = true;
                shape_is_notes_body = false;
            }
            Ok(Event::End(e)) if e.name().as_ref() == b"p:sp" => {
                in_shape = false;
                shape_is_notes_body = false;
            }
            Ok(Event::Empty(e)) | Ok(Event::Start(e))
                if in_shape && e.name().as_ref() == b"p:ph" =>
            {
                let is_body = e
                    .attributes()
                    .flatten()
                    .any(|a| a.key.as_ref() == b"type" && a.value.as_ref() == b"body");
                if is_body {
                    shape_is_notes_body = true;
                }
            }
            Ok(Event::Start(e)) if e.name().as_ref() == b"a:t" => in_run_text = shape_is_notes_body,
            Ok(Event::End(e)) if e.name().as_ref() == b"a:t" => in_run_text = false,
            Ok(Event::Text(t)) if in_run_text => {
                text.push_str(&t.unescape().unwrap_or_default());
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    text
}

pub fn extract_notes(path: &Path) -> Result<Vec<Option<String>>, PipelineError> {
    let file = std::fs::File::open(path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| PipelineError::PptxConversionFailed(format!("not a valid pptx zip: {e}")))?;

    let presentation_xml = read_zip_entry(&mut archive, "ppt/presentation.xml")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing ppt/presentation.xml".into()))?;
    let presentation_rels = read_zip_entry(&mut archive, "ppt/_rels/presentation.xml.rels")
        .ok_or_else(|| PipelineError::PptxConversionFailed("missing presentation.xml.rels".into()))?;

    let mut notes = Vec::new();
    for rel_id in slide_rel_ids(&presentation_xml) {
        let slide_target = match rel_target(&presentation_rels, &rel_id) {
            Some(t) => t,
            None => { notes.push(None); continue; }
        };
        // slide_target looks like "slides/slide1.xml"; its rels file sits next to it.
        let slide_file_name = slide_target.rsplit('/').next().unwrap_or(&slide_target);
        let slide_rels_path = format!("ppt/slides/_rels/{slide_file_name}.rels");

        let slide_rels = match read_zip_entry(&mut archive, &slide_rels_path) {
            Some(x) => x,
            None => { notes.push(None); continue; }
        };

        let notes_target = match notes_slide_path(&slide_rels) {
            Some(t) => t,
            None => { notes.push(None); continue; }
        };
        // notes_target looks like "../notesSlides/notesSlide1.xml", relative to ppt/slides/.
        let notes_path = format!(
            "ppt/notesSlides/{}",
            notes_target.rsplit('/').next().unwrap_or(&notes_target)
        );

        match read_zip_entry(&mut archive, &notes_path) {
            Some(xml) => {
                let text = extract_text_runs(&xml);
                notes.push(if text.trim().is_empty() { None } else { Some(text) });
            }
            None => notes.push(None),
        }
    }

    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::FileOptions;

    /// Builds a minimal two-slide pptx with notes only on slide 2, using just
    /// enough OOXML structure for `extract_notes` to find the relationship
    /// chain: presentation.xml -> slideN.xml -> _rels -> notesSlideN.xml.
    fn write_test_pptx(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts).unwrap();
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst>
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
        zip.write_all(b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>").unwrap();

        zip.start_file("ppt/slides/_rels/slide2.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide2.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/notesSlides/notesSlide2.xml", opts).unwrap();
        zip.write_all(br#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:txBody>
                    <a:p><a:r><a:t>Remember to mention the </a:t></a:r><a:r><a:t>benchmark numbers.</a:t></a:r></a:p>
                </p:txBody></p:sp>
            </p:spTree></p:cSld>
        </p:notes>"#).unwrap();

        zip.finish().unwrap();
    }

    /// Builds a one-slide pptx whose notes page has an *empty* body
    /// placeholder plus a slide-number placeholder — the real-world shape
    /// PowerPoint always adds to a notes page's footer. The slide-number
    /// field caches its rendered value as plain `<a:t>` text (here "1"),
    /// which a naive "grab every <a:t> in the file" extractor would
    /// mistake for a real note.
    fn write_test_pptx_with_only_slide_number_placeholder(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts: FileOptions<()> = FileOptions::default();

        zip.start_file("ppt/presentation.xml", opts).unwrap();
        zip.write_all(br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
        </p:presentation>"#).unwrap();

        zip.start_file("ppt/_rels/presentation.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/slides/slide1.xml", opts).unwrap();
        zip.write_all(b"<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"/>").unwrap();

        zip.start_file("ppt/slides/_rels/slide1.xml.rels", opts).unwrap();
        zip.write_all(br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/>
        </Relationships>"#).unwrap();

        zip.start_file("ppt/notesSlides/notesSlide1.xml", opts).unwrap();
        zip.write_all(br#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
            <p:cSld><p:spTree>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:txBody>
                    <a:p><a:endParaRPr lang="ru-RU" dirty="0"/></a:p>
                </p:txBody></p:sp>
                <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="10"/></p:nvPr></p:nvSpPr><p:txBody>
                    <a:p><a:fld id="{62FBD427-8304-4799-BB2C-EC4262ACC8B7}" type="slidenum"><a:t>1</a:t></a:fld></a:p>
                </p:txBody></p:sp>
            </p:spTree></p:cSld>
        </p:notes>"#).unwrap();

        zip.finish().unwrap();
    }

    #[test]
    fn extracts_notes_only_for_slides_that_have_them() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-notes-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.pptx");
        write_test_pptx(&path);

        let notes = extract_notes(&path).expect("extract_notes should succeed");

        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0], None);
        assert_eq!(
            notes[1].as_deref(),
            Some("Remember to mention the benchmark numbers.")
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ignores_the_slide_number_placeholders_cached_field_text() {
        let dir = std::env::temp_dir().join(format!("presenter-kit-notes-slidenum-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.pptx");
        write_test_pptx_with_only_slide_number_placeholder(&path);

        let notes = extract_notes(&path).expect("extract_notes should succeed");

        assert_eq!(notes, vec![None], "slide-number placeholder text must not count as notes");

        std::fs::remove_dir_all(&dir).ok();
    }
}
