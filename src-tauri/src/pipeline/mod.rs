use std::path::Path;

use crate::deck::Deck;

pub mod chart_overlay;
pub mod chart_render;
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
    #[allow(dead_code)] // not wired into the conversion pipeline yet (Task 13)
    #[error("keynote slide rendering failed: {0}")]
    KeynoteRenderFailed(String),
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
        other => Err(PipelineError::UnsupportedExtension(other.to_string())),
    }
}

pub fn convert(path: &Path) -> Result<Deck, PipelineError> {
    let slides = match detect_format(path)? {
        Format::Pdf => pdf::render_pdf(path)?,
        Format::Pptx => pptx::render_pptx(path)?,
        Format::Key => {
            let exported = keynote::export_key_to_pptx(path)?;
            pptx::render_pptx(&exported)?
        }
    };
    Ok(Deck { slides })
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
}
