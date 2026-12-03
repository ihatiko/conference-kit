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
    #[error("the presentation has no slides")]
    NoSlides,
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
const fn should_fall_back_to_keynote_app(err: &PipelineError) -> bool {
    matches!(err, PipelineError::KeynoteSchemaUnrecognized(_))
}

/// `work` over every item on all cores, results in the items' order. Workers
/// pull the next index from a shared counter, so a few heavy slides do not
/// leave the other cores idle.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(items.len());
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(index) else { return mine };
                        mine.push((index, work(item)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
            .collect()
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[allow(clippy::print_stderr, reason = "the app has no logger: the fallback notice goes to the developer console")]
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
    deck_of(slides, web_html)
}

/// Everything downstream (the current slide, the windows) needs a slide: a
/// file without any is refused here rather than panicking later.
fn deck_of(slides: Vec<crate::deck::Slide>, web_html: Option<String>) -> Result<Deck, PipelineError> {
    if slides.is_empty() {
        return Err(PipelineError::NoSlides);
    }
    Ok(Deck { slides, web_html })
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "rust-testing: every test returns Result, even one with nothing to propagate")]
mod tests {
    use super::*;

    #[test]
    fn test_detect_format_recognizes_pdf() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(detect_format(Path::new("talk.pdf"))?, Format::Pdf);
        Ok(())
    }

    #[test]
    fn test_detect_format_recognizes_pptx_and_pptm() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(detect_format(Path::new("talk.pptx"))?, Format::Pptx);
        assert_eq!(detect_format(Path::new("talk.pptm"))?, Format::Pptx);
        Ok(())
    }

    #[test]
    fn test_in_parallel_keeps_the_items_order() -> Result<(), Box<dyn std::error::Error>> {
        let items: Vec<u64> = (0..100).collect();
        // Workers finish out of order: item 0 completes only after another
        // worker has done the last item. A lone worker would wait on itself.
        let several_workers = std::thread::available_parallelism()?.get() > 1;
        let (last_done, wait_for_last) = std::sync::mpsc::channel();
        let wait_for_last = std::sync::Mutex::new(wait_for_last);

        let squares = in_parallel(&items, |&n| {
            if n == 0 && several_workers {
                wait_for_last.lock().map_err(|e| e.to_string())?.recv().map_err(|e| e.to_string())?;
            }
            if n == 99 {
                last_done.send(()).map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(n * n)
        })
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;

        assert_eq!(squares, items.iter().map(|n| n * n).collect::<Vec<_>>());
        Ok(())
    }

    #[test]
    fn test_deck_of_refuses_a_file_without_slides() -> Result<(), Box<dyn std::error::Error>> {
        let result = deck_of(Vec::new(), None);
        assert!(matches!(result, Err(PipelineError::NoSlides)), "got {result:?}");
        Ok(())
    }

    #[test]
    fn test_detect_format_recognizes_html() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(detect_format(Path::new("talk.html"))?, Format::Html);
        assert_eq!(detect_format(Path::new("talk.HTM"))?, Format::Html);
        Ok(())
    }

    #[test]
    fn test_detect_format_recognizes_key() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(detect_format(Path::new("talk.key"))?, Format::Key);
        Ok(())
    }

    #[test]
    fn test_detect_format_is_case_insensitive() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(detect_format(Path::new("talk.PDF"))?, Format::Pdf);
        Ok(())
    }

    #[test]
    fn test_detect_format_rejects_odp_explicitly() -> Result<(), Box<dyn std::error::Error>> {
        let result = detect_format(Path::new("talk.odp"));
        assert!(
            matches!(&result, Err(PipelineError::UnsupportedExtension(ext)) if ext == "odp"),
            "got {result:?}"
        );
        Ok(())
    }

    #[test]
    fn test_detect_format_rejects_missing_extension() -> Result<(), Box<dyn std::error::Error>> {
        let result = detect_format(Path::new("talk"));
        assert!(result.is_err(), "got {result:?}");
        Ok(())
    }

    #[test]
    fn test_should_fall_back_to_keynote_app_only_for_an_unrecognized_schema() -> Result<(), Box<dyn std::error::Error>> {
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
        Ok(())
    }

    /// A `.key` that unzips fine but holds no `.iwa`, i.e. the one thing
    /// that must make `convert()` give up on the native path and fall back.
    fn unparseable_key_fixture(name: &str) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "presenter-kit-fallback-{name}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir)?;
        let key_path = dir.join("no-iwa.key");
        let file = std::fs::File::create(&key_path)?;
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("Metadata.plist", zip::write::FileOptions::<()>::default())?;
        zip.finish()?;
        Ok(key_path)
    }

    #[test]
    fn test_convert_falls_back_to_keynote_app_export_when_native_schema_is_unrecognized() -> Result<(), Box<dyn std::error::Error>> {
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
            return Ok(());
        }

        let key_path = unparseable_key_fixture("nokeynote")?;
        let result = convert(&key_path);

        assert!(
            matches!(result, Err(PipelineError::KeynoteNotInstalled)),
            "without Keynote.app, convert() must reach the fallback and report KeynoteNotInstalled, not surface KeynoteSchemaUnrecognized directly: {result:?}"
        );

        let _ = std::fs::remove_dir_all(key_path.parent().ok_or("the fixture lives in its own folder")?);
        Ok(())
    }

    #[test]
    #[ignore = "drives a real Keynote.app export: needs Keynote installed and takes ~2 minutes to hit osascript's Apple Event timeout"]
    fn test_convert_reaches_a_real_keynote_app_export_when_native_schema_is_unrecognized() -> Result<(), Box<dyn std::error::Error>> {
        assert!(
            keynote::is_keynote_installed(),
            "this test is only meaningful with Keynote.app installed"
        );

        let key_path = unparseable_key_fixture("keynote")?;
        let result = convert(&key_path);

        // Keynote is asked to open a file that is definitely not a
        // presentation: that must fail as an export error, not a panic and
        // not the schema error convert() was supposed to swallow.
        assert!(
            matches!(result, Err(PipelineError::KeynoteExportFailed(_))),
            "a garbage .key must fail at export, not surface the original schema error: {result:?}"
        );

        let _ = std::fs::remove_dir_all(key_path.parent().ok_or("the fixture lives in its own folder")?);
        Ok(())
    }
}

/// Opens every file in the folder `DECKS` names and prints what came out:
/// a regression run over real talks, which live outside the repository.
/// `DECKS=~/talks cargo test --release --lib every_deck_in -- --ignored --nocapture`
#[cfg(test)]
mod real_decks {
    #[test]
    #[ignore = "needs a folder of real decks in DECKS"]
    #[allow(clippy::print_stderr, reason = "the per-deck lines on stderr are this regression run's report")]
    fn test_every_deck_in_the_decks_folder_opens() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::var("DECKS").map_err(|_| "DECKS must name a folder of decks")?;
        let mut failed = Vec::new();
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let result = super::convert(&path);
            let name = path.file_name().ok_or("a folder entry has a name")?.to_string_lossy().into_owned();
            match result {
                Ok(deck) => {
                    let kinds: std::collections::BTreeMap<&str, usize> = deck.slides.iter().fold(std::collections::BTreeMap::default(), |mut m, s| {
                        *m.entry(match &s.content { crate::deck::SlideContent::Image { .. } => "img", crate::deck::SlideContent::Html { .. } => "html", crate::deck::SlideContent::ImageFrames { .. } => "frames", crate::deck::SlideContent::Web { .. } => "web" }).or_default() += 1; m });
                    let notes = deck.slides.iter().filter(|s| s.notes.is_some()).count();
                    let flagged = deck.slides.iter().filter(|s| s.is_probably_notes_export).count();
                    let overlays: usize = deck.slides.iter().map(|s| s.overlays.len()).sum();
                    eprintln!("OK  {name}: {} slides {kinds:?} notes={notes} flagged={flagged} overlays={overlays}", deck.slides.len());
                }
                Err(e) => {
                    eprintln!("ERR {name}: {e}");
                    failed.push(name);
                }
            }
        }
        assert!(failed.is_empty(), "did not open: {failed:?}");
        Ok(())
    }
}
