use std::path::Path;

use crate::deck::Deck;

pub mod chart_overlay;
pub mod chart_render;
pub mod html;
pub mod keynote;
pub mod keynote_native;
pub mod notes;
pub mod pdf;
pub mod pptx;
pub mod video_overlay;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Pptx,
    Key,
    Html,
}

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error("unsupported file extension: {0}")]
    UnsupportedExtension(String),
    #[error("Keynote is not installed at /Applications/Keynote.app")]
    KeynoteNotInstalled,
    #[error("Keynote export failed: {0}")]
    KeynoteExportFailed(String),
    #[error("pptx conversion failed: {0}")]
    PptxConversionFailed(String),
    #[error("chart render failed: {0}")]
    ChartRenderFailed(String),
    #[error("pdf rendering failed: {0}")]
    PdfRenderingFailed(String),
    #[error("keynote schema not recognized: {0}")]
    KeynoteSchemaUnrecognized(String),
    #[error("keynote slide rendering failed: {0}")]
    KeynoteRenderFailed(String),
    #[error("unsupported HTML: {0}")]
    UnsupportedHtml(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn detect_format(path: &Path) -> Result<Format, PipelineError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    match ext.as_str() {
        "pdf" => Ok(Format::Pdf),
        "pptx" | "pptm" => Ok(Format::Pptx),
        "key" => Ok(Format::Key),
        "html" | "htm" => Ok(Format::Html),
        other => Err(PipelineError::UnsupportedExtension(other.to_string())),
    }
}

/// Whether a native-Keynote-rendering failure earns a second attempt via
/// Keynote.app's own export.
///
/// Exactly one error means "yes": `KeynoteSchemaUnrecognized`, i.e. we could
/// not parse the file's envelope at all, so we have no basis to claim the
/// native renderer understood it. Everything else — a malformed drawable, an
/// unreadable image, a chart that would not draw, an I/O failure — means we
/// *did* recognize the file and something inside it genuinely failed. Those
/// must surface to the user rather than silently degrading to the slow,
/// lossy, Keynote.app-dependent path.
///
/// Split out of `convert()` so the rule can be tested directly, without
/// depending on whether the machine running the tests has Keynote installed.
fn should_fall_back_to_keynote_app(err: &PipelineError) -> bool {
    matches!(err, PipelineError::KeynoteSchemaUnrecognized(_))
}

pub fn convert(path: &Path) -> Result<Deck, PipelineError> {
    let mut web_html = None;
    let slides = match detect_format(path)? {
        Format::Pdf => pdf::render_pdf(path)?,
        Format::Pptx => pptx::render_pptx(path)?,
        // Native rendering first; Keynote.app is the emergency fallback, not
        // the normal route.
        Format::Key => match keynote_native::render_keynote_native(path) {
            Ok(slides) => slides,
            Err(err) if should_fall_back_to_keynote_app(&err) => {
                eprintln!("keynote_native: falling back to Keynote.app export ({err})");
                let exported = keynote::export_key_to_pptx(path)?;
                pptx::render_pptx(&exported)?
            }
            Err(other) => return Err(other),
        },
        Format::Html => {
            let (slides, html) = html::render_html(path)?;
            web_html = Some(html);
            slides
        }
    };
    Ok(Deck { slides, web_html })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_pdf() {
        assert_eq!(detect_format(Path::new("talk.pdf")).unwrap(), Format::Pdf);
    }

    #[test]
    fn detects_pptx_and_pptm() {
        assert_eq!(detect_format(Path::new("talk.pptx")).unwrap(), Format::Pptx);
        assert_eq!(detect_format(Path::new("talk.pptm")).unwrap(), Format::Pptx);
    }

    #[test]
    fn detects_html() {
        assert_eq!(detect_format(Path::new("talk.html")).unwrap(), Format::Html);
        assert_eq!(detect_format(Path::new("talk.HTM")).unwrap(), Format::Html);
    }

    #[test]
    fn detects_key() {
        assert_eq!(detect_format(Path::new("talk.key")).unwrap(), Format::Key);
    }

    #[test]
    fn is_case_insensitive() {
        assert_eq!(detect_format(Path::new("talk.PDF")).unwrap(), Format::Pdf);
    }

    #[test]
    fn rejects_odp_explicitly() {
        let err = detect_format(Path::new("talk.odp")).unwrap_err();
        assert!(matches!(err, PipelineError::UnsupportedExtension(ext) if ext == "odp"));
    }

    #[test]
    fn rejects_missing_extension() {
        assert!(detect_format(Path::new("talk")).is_err());
    }

    #[test]
    fn only_an_unrecognized_schema_falls_back_to_keynote_app() {
        // The core constraint of the native path, pinned without needing
        // Keynote.app: an envelope we could not parse may be retried through
        // Keynote's own export; anything we recognized and then failed to
        // render must reach the user instead of silently degrading.
        assert!(should_fall_back_to_keynote_app(
            &PipelineError::KeynoteSchemaUnrecognized("not a zip".into())
        ));

        for err in [
            PipelineError::KeynoteRenderFailed("bad shape".into()),
            PipelineError::ChartRenderFailed("chart would not draw".into()),
            PipelineError::PptxConversionFailed("boom".into()),
            PipelineError::PdfRenderingFailed("boom".into()),
            PipelineError::KeynoteExportFailed("boom".into()),
            PipelineError::KeynoteNotInstalled,
            PipelineError::UnsupportedExtension("odp".into()),
            PipelineError::Io(std::io::Error::other("disk gone")),
        ] {
            assert!(
                !should_fall_back_to_keynote_app(&err),
                "{err:?} must propagate to the user, not silently degrade to the Keynote.app path"
            );
        }
    }

    /// A `.key` that unzips fine but holds no `.iwa`, i.e. the one thing
    /// that must make `convert()` give up on the native path and fall back.
    fn unparseable_key_fixture(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-fallback-{name}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_path = dir.join("no-iwa.key");
        let file = std::fs::File::create(&key_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Metadata.plist", zip::write::FileOptions::<()>::default())
            .unwrap();
        zip.finish().unwrap();
        key_path
    }

    #[test]
    fn convert_falls_back_to_keynote_app_export_when_native_schema_is_unrecognized() {
        // Whatever convert() returns here, it must not be the original
        // KeynoteSchemaUnrecognized: that error has to have been caught and
        // replaced, which is what proves the fallback arm actually ran
        // rather than the error propagating straight out.
        //
        // Keynote.app installed turns this into a ~2 minute test — Keynote
        // puts up a modal for a file it cannot open and osascript only gives
        // up at its 120s Apple Event timeout — so that half lives in the
        // #[ignore]-d twin below, runnable on demand and by Task 17.
        if keynote::is_keynote_installed() {
            return;
        }

        let key_path = unparseable_key_fixture("nokeynote");
        let result = convert(&key_path);

        assert!(
            matches!(result, Err(PipelineError::KeynoteNotInstalled)),
            "without Keynote.app, convert() must reach the fallback and report KeynoteNotInstalled, not surface KeynoteSchemaUnrecognized directly: {result:?}"
        );

        std::fs::remove_dir_all(key_path.parent().unwrap()).ok();
    }

    #[test]
    #[ignore = "drives a real Keynote.app export: needs Keynote installed and takes ~2 minutes to hit osascript's Apple Event timeout"]
    fn convert_reaches_a_real_keynote_app_export_when_native_schema_is_unrecognized() {
        assert!(
            keynote::is_keynote_installed(),
            "this test is only meaningful with Keynote.app installed"
        );

        let key_path = unparseable_key_fixture("keynote");
        let result = convert(&key_path);

        // Keynote is asked to open a file that is definitely not a
        // presentation: that must fail as an export error, not a panic and
        // not the schema error convert() was supposed to swallow.
        assert!(
            matches!(result, Err(PipelineError::KeynoteExportFailed(_))),
            "a garbage .key must fail at export, not surface the original schema error: {result:?}"
        );

        std::fs::remove_dir_all(key_path.parent().unwrap()).ok();
    }
}
