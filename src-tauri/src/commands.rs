use crate::deck::{Slide, SlideContent};
use crate::pipeline;
use crate::presentation::{PresentationState, TimerSnapshot};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

const THUMBNAIL_WIDTH: u32 = 320;

/// `get_deck_summary` exists only to feed the thumbnail scrubber rail — it must
/// never ship full-resolution content. Confirmed on a real multi-page PDF:
/// sending every page's full 1920px-wide PNG (the size used for the actual
/// on-screen slide) as one JSON array stalled the UI for minutes, since
/// Tauri's IPC serializes/parses the whole base64 blob as one JSON string.
/// Overlays (video/chart) are dropped too — a thumbnail has no use for a
/// composited `<video>` element's embedded base64 data either.
fn thumbnail_slide(slide: &Slide) -> Slide {
    let mut thumb = slide.clone();
    thumb.overlays = Vec::new();
    match &slide.content {
        SlideContent::Image { base64_png } => {
            if let Some(small) = downscale_png_base64(base64_png, THUMBNAIL_WIDTH) {
                thumb.content = SlideContent::Image { base64_png: small };
            }
        }
        SlideContent::Html { markup } => {
            thumb.content = SlideContent::Html { markup: strip_embedded_images(markup) };
        }
        // The rail shows one image per slide, not per build step: the last
        // frame is the fully built slide, i.e. what the slide "looks like".
        SlideContent::ImageFrames { base64_pngs } => {
            if let Some(small) = base64_pngs
                .last()
                .and_then(|last| downscale_png_base64(last, THUMBNAIL_WIDTH))
            {
                thumb.content = SlideContent::ImageFrames { base64_pngs: vec![small] };
            }
        }
        // already tiny: the page itself lives in the deck's HTML
        SlideContent::Web { .. } => {}
    }
    thumb
}

// A pptx2html-core slide's markup embeds every picture as a full-resolution
// base64 data URI directly inline (a single real slide's markup measured
// 6+ MB, almost entirely image data) — the same "must never ship
// full-resolution content to the thumbnail rail" problem thumbnail_slide
// already handles for PDF's Image variant, just missed for Html. Confirmed
// on real hardware: rendering ~30-60 of these into the thumbnail strip at
// once was enough to crash WKWebView's WebContent process (visible as a
// blank white app window) on a pptx deck, while an equivalent PDF deck
// (small per-thumbnail payload via downscale_png_base64 above) never did.
// Blanks out each embedded image's payload with a 1x1 transparent PNG —
// thumbnails are 118x66px in the UI, so the photo itself is imperceptible
// there anyway; layout, colors, and text all survive untouched.
const BLANK_PIXEL_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

fn strip_embedded_images(html: &str) -> String {
    let mut result = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(rel_start) = rest.find("data:image/") {
        result.push_str(&rest[..rel_start]);
        let tail = &rest[rel_start..];
        let Some(b64_offset) = tail.find("base64,") else {
            // Not actually a base64 data URI (unexpected shape) — leave
            // this occurrence untouched and keep scanning past it.
            result.push_str("data:image/");
            rest = &tail["data:image/".len()..];
            continue;
        };
        let payload_start = b64_offset + "base64,".len();
        let payload = &tail[payload_start..];
        // Base64's alphabet (A-Za-z0-9+/=) never overlaps with the
        // delimiters that can follow it here — a closing quote for
        // `src="..."` or a closing paren for CSS `url(...)` — so the first
        // non-base64 character is always exactly where the payload ends,
        // regardless of which of those two contexts this occurrence is in.
        let payload_len = payload
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '='))
            .unwrap_or(payload.len());
        result.push_str("data:image/png;base64,");
        result.push_str(BLANK_PIXEL_PNG_BASE64);
        rest = &payload[payload_len..];
    }
    result.push_str(rest);
    result
}

fn downscale_png_base64(base64_png: &str, target_width: u32) -> Option<String> {
    let bytes = STANDARD.decode(base64_png).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let (width, height) = (u64::from(img.width()), u64::from(img.height()));
    // rounded to the nearest pixel, at least one
    let target_height = u32::try_from((height * u64::from(target_width) + width / 2).checked_div(width)?).ok()?.max(1);
    let small = img.thumbnail(target_width, target_height);
    let mut out = Vec::new();
    small.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(STANDARD.encode(out))
}

#[derive(Serialize, Clone)]
pub struct SlideChangedPayload {
    /// Changes whenever another deck is opened, so a window can tell a new
    /// deck from a step within the same one.
    pub deck_id: u64,
    /// Only the frame on screen: a Keynote slide's other build steps would
    /// otherwise ride along on every keypress.
    pub current: Slide,
    /// Only its first frame, and no video: it is a preview.
    pub next: Option<Slide>,
    pub current_index: usize,
    pub current_frame: usize,
    pub slide_count: usize,
    pub timer: TimerSnapshot,
    // Whether *any* slide in the deck has notes — not just the current one.
    // The speaker-screen grid layout uses this (rather than the current
    // slide's own notes) to decide whether to reserve space for the notes
    // column, so the layout doesn't reshape itself slide-to-slide for a deck
    // where only some slides have notes.
    pub deck_has_notes: bool,
}

pub type SharedPresentation = Mutex<Option<PresentationState>>;

/// What a command can fail with. Reaches the frontend as its message text,
/// which `pipelineErrorToUserMessage` matches on.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("no presentation open")]
    NoPresentation,
    #[error("the open presentation is not an HTML deck")]
    NotAWebDeck,
    #[error("a track program is saved as a .json file")]
    ProgramNotJson,
    #[error("a splash screen is a PNG, JPEG, WebP or GIF picture")]
    NotAnImage,
    #[error(transparent)]
    Pipeline(#[from] pipeline::PipelineError),
    #[error(transparent)]
    Tauri(#[from] tauri::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Serialize for CommandError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

fn payload(state: &PresentationState) -> SlideChangedPayload {
    SlideChangedPayload {
        deck_id: state.deck_id(),
        current: with_frames(state.current_slide(), state.current_frame()..state.current_frame() + 1, true),
        next: state.next_slide().map(|slide| with_frames(slide, 0..1, false)),
        current_index: state.current_index(),
        current_frame: state.current_frame(),
        slide_count: state.slide_count(),
        timer: state.timer_snapshot(),
        deck_has_notes: state.deck_slides().iter().any(|s| s.notes.is_some()),
    }
}

/// A copy of `slide` carrying only the build frames in `frames` (clamped to
/// the ones it has), with or without its videos.
fn with_frames(slide: &Slide, frames: std::ops::Range<usize>, videos: bool) -> Slide {
    let content = match &slide.content {
        SlideContent::ImageFrames { base64_pngs } => {
            let last = base64_pngs.len().saturating_sub(1);
            let frames = frames.start.min(last)..frames.end.min(base64_pngs.len()).max(frames.start.min(last) + 1);
            SlideContent::ImageFrames { base64_pngs: base64_pngs[frames].to_vec() }
        }
        other => other.clone(),
    };
    Slide {
        content,
        notes: slide.notes.clone(),
        is_probably_notes_export: slide.is_probably_notes_export,
        overlays: slide
            .overlays
            .iter()
            .filter(|o| videos || !matches!(o.content, crate::deck::OverlayContent::Video { .. }))
            .cloned()
            .collect(),
    }
}

/// The state lock, even after a panic mid-update: it holds plain data.
fn lock(state: &SharedPresentation) -> std::sync::MutexGuard<'_, Option<PresentationState>> {
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Runs `f` on the open presentation. The lock is released when it returns,
/// before the caller emits anything.
fn with_open<T>(state: &SharedPresentation, f: impl FnOnce(&mut PresentationState) -> T) -> Result<T, CommandError> {
    lock(state).as_mut().map(f).ok_or(CommandError::NoPresentation)
}

fn emit_slide_changed(app: &AppHandle, payload: &SlideChangedPayload) -> Result<(), CommandError> {
    Ok(app.emit("slide-changed", payload)?)
}

// Plain (non-async) Tauri commands run inline on the thread that dispatches
// them, which on macOS is the WKWebView IPC callback's thread — effectively
// the main thread. Converting a real deck (pdfium rendering + PNG encoding
// per page) took 37s in a debug build for a 68-slide PDF; running that
// synchronously here freezes the whole app (macOS shows the beachball) for
// the entire duration. spawn_blocking moves the CPU-bound work off that path.
#[tauri::command]
pub async fn open_presentation(
    path: String,
    talk_duration_secs: u64,
    qa_duration_secs: u64,
    app: AppHandle,
    state: State<'_, SharedPresentation>,
) -> Result<SlideChangedPayload, CommandError> {
    let deck = tauri::async_runtime::spawn_blocking(move || pipeline::convert(std::path::Path::new(&path))).await??;
    let new_state = PresentationState::new(deck, talk_duration_secs, qa_duration_secs);
    let p = payload(&new_state);
    *lock(&state) = Some(new_state);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn start_timer(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, CommandError> {
    let snapshot = with_open(&state, |s| {
        s.start_timer();
        s.timer_snapshot()
    })?;
    app.emit("timer-changed", &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn start_qa(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, CommandError> {
    let snapshot = with_open(&state, |s| {
        s.start_qa();
        s.timer_snapshot()
    })?;
    app.emit("timer-changed", &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn finish_talk(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, CommandError> {
    let snapshot = with_open(&state, |s| {
        s.finish_talk();
        s.timer_snapshot()
    })?;
    app.emit("timer-changed", &snapshot)?;
    Ok(snapshot)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn next_slide(app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, CommandError> {
    let p = with_open(&state, |s| {
        s.next();
        payload(s)
    })?;
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn prev_slide(app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, CommandError> {
    let p = with_open(&state, |s| {
        s.prev();
        payload(s)
    })?;
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn go_to_slide(index: usize, app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, CommandError> {
    let p = with_open(&state, |s| {
        s.go_to(index);
        payload(s)
    })?;
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

/// Picture formats a splash screen takes; the windows show them as they are.
pub const SPLASH_IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];

/// A splash picture's bytes. Only picture files: a window cannot read any
/// other file through this.
fn splash_image_bytes(path: &std::path::Path) -> Result<Vec<u8>, CommandError> {
    let is_image = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SPLASH_IMAGE_EXTENSIONS.iter().any(|ok| e.eq_ignore_ascii_case(ok)));
    if !is_image {
        return Err(CommandError::NotAnImage);
    }
    Ok(std::fs::read(path)?)
}

/// One splash picture as raw bytes, for the windows to show as a `Blob`.
#[tauri::command]
pub async fn splash_image(path: String) -> Result<tauri::ipc::Response, CommandError> {
    let bytes = tauri::async_runtime::spawn_blocking(move || splash_image_bytes(std::path::Path::new(&path))).await??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// A program file is only ever a `.json` file the user picked in a dialog
/// this side opens: no window (and no deck running in one) can name a path.
fn program_path(path: &std::path::Path) -> Result<&std::path::Path, CommandError> {
    let is_json = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_json { Ok(path) } else { Err(CommandError::ProgramNotJson) }
}

fn pick_program_file(app: &AppHandle, save: bool, suggested_name: String) -> Option<std::path::PathBuf> {
    use tauri_plugin_dialog::DialogExt;
    let dialog = app.dialog().file().add_filter("Программа трека", &["json"]);
    let picked = if save {
        dialog.set_title("Сохранить программу").set_file_name(suggested_name).blocking_save_file()
    } else {
        dialog.set_title("Открыть программу").blocking_pick_file()
    };
    picked.and_then(|p| p.into_path().ok())
}

/// Asks where to save, then writes the program there. `false` when the user
/// cancels.
#[tauri::command]
pub async fn save_program(json: String, suggested_name: String, app: AppHandle) -> Result<bool, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = pick_program_file(&app, true, suggested_name) else { return Ok(false) };
        std::fs::write(program_path(&path)?, json)?;
        Ok(true)
    })
    .await?
}

/// Asks which program to open and returns its text; `None` when the user
/// cancels.
#[tauri::command]
pub async fn load_program(app: AppHandle) -> Result<Option<String>, CommandError> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(path) = pick_program_file(&app, false, String::new()) else { return Ok(None) };
        Ok(Some(std::fs::read_to_string(program_path(&path)?)?))
    })
    .await?
}

/// The open live HTML deck's whole document, as raw bytes: each window
/// fetches it once instead of it riding along in every slide-changed.
#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn web_deck_html(state: State<SharedPresentation>) -> Result<tauri::ipc::Response, CommandError> {
    let html = with_open(&state, |s| s.web_html().map(|html| html.as_bytes().to_vec()))?;
    Ok(tauri::ipc::Response::new(html.ok_or(CommandError::NotAWebDeck)?))
}

#[tauri::command]
#[allow(clippy::needless_pass_by_value, reason = "Tauri hands command arguments over by value")]
pub fn set_web_clicks(index: usize, clicks: u32, state: State<SharedPresentation>) -> Result<(), CommandError> {
    with_open(&state, |s| s.set_web_clicks(index, clicks))
}

#[tauri::command]
pub async fn get_deck_summary(state: State<'_, SharedPresentation>) -> Result<Vec<Slide>, CommandError> {
    let slides = with_open(&state, |s| s.deck_slides().to_vec())?;
    Ok(tauri::async_runtime::spawn_blocking(move || slides.iter().map(thumbnail_slide).collect()).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::{Overlay, OverlayContent};

    fn full_res_png_base64() -> Result<String, Box<dyn std::error::Error>> {
        let img = image::RgbImage::from_fn(1920, 1080, |x, y| image::Rgb([x.to_le_bytes()[0], y.to_le_bytes()[0], 0]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)?;
        Ok(STANDARD.encode(bytes))
    }

    #[test]
    fn test_thumbnail_slide_shrinks_a_full_resolution_image_far_below_the_original() -> Result<(), Box<dyn std::error::Error>> {
        let original = full_res_png_base64()?;
        let slide = Slide {
            content: SlideContent::Image { base64_png: original.clone() },
            notes: None,
            is_probably_notes_export: false,
            overlays: Vec::new(),
        };

        let thumb = thumbnail_slide(&slide);

        let SlideContent::Image { base64_png: small } = &thumb.content else {
            return Err(format!("thumbnail must still be an Image slide, got {:?}", thumb.content).into());
        };
        assert!(
            small.len() < original.len() / 4,
            "thumbnail ({} b64 chars) should be far smaller than the full-res original ({} b64 chars)",
            small.len(),
            original.len()
        );

        let decoded = image::load_from_memory(&STANDARD.decode(small)?)?;
        assert_eq!(decoded.width(), THUMBNAIL_WIDTH);
        Ok(())
    }

    #[test]
    fn test_thumbnail_slide_strips_embedded_base64_images_from_html_markup() -> Result<(), Box<dyn std::error::Error>> {
        let big_payload = "A".repeat(2_000_000);
        let markup = format!(
            r#"<div class="pptx-container"><div class="slide" style="background-image: url(data:image/jpeg;base64,{big_payload})"><img class="shape-image" src="data:image/png;base64,{big_payload}"></div></div>"#
        );
        let slide = Slide {
            content: SlideContent::Html { markup: markup.clone() },
            notes: None,
            is_probably_notes_export: false,
            overlays: Vec::new(),
        };

        let thumb = thumbnail_slide(&slide);

        let SlideContent::Html { markup: small } = &thumb.content else {
            return Err(format!("thumbnail must still be an Html slide, got {:?}", thumb.content).into());
        };
        assert!(
            small.len() < markup.len() / 100,
            "thumbnail markup ({} chars) should be far smaller than the original ({} chars)",
            small.len(),
            markup.len()
        );
        assert!(small.contains("pptx-container") && small.contains("shape-image"), "non-image structure/classes must survive");
        assert!(!small.contains(&big_payload), "the original image payload must not survive");
        Ok(())
    }

    #[test]
    #[allow(clippy::unnecessary_wraps, reason = "the team test standard: every test returns Result")]
    fn test_thumbnail_slide_strips_overlays() -> Result<(), Box<dyn std::error::Error>> {
        let slide = Slide {
            content: SlideContent::Html { markup: "<div></div>".into() },
            notes: None,
            is_probably_notes_export: false,
            overlays: vec![Overlay {
                x_px: 0.0,
                y_px: 0.0,
                width_px: 10.0,
                height_px: 10.0,
                content: OverlayContent::Chart { base64_png: "irrelevant".into() },
            }],
        };

        let thumb = thumbnail_slide(&slide);

        assert!(thumb.overlays.is_empty(), "thumbnails must not carry overlay payloads");
        Ok(())
    }

    #[test]
    fn test_slide_change_carries_only_the_frames_on_screen_and_no_video_in_the_preview() -> Result<(), Box<dyn std::error::Error>> {
        let slide = Slide {
            content: SlideContent::ImageFrames { base64_pngs: vec!["a".into(), "b".into(), "c".into()] },
            notes: None,
            is_probably_notes_export: false,
            overlays: vec![Overlay {
                x_px: 0.0,
                y_px: 0.0,
                width_px: 1.0,
                height_px: 1.0,
                content: OverlayContent::Video { mime: "video/mp4".into(), base64_data: "v".into() },
            }],
        };
        let frames = |s: &Slide| -> Result<Vec<String>, String> {
            match &s.content {
                SlideContent::ImageFrames { base64_pngs } => Ok(base64_pngs.clone()),
                other => Err(format!("expected ImageFrames, got {other:?}")),
            }
        };

        assert_eq!(frames(&with_frames(&slide, 1..2, true))?, ["b"]);
        assert_eq!(frames(&with_frames(&slide, 9..10, true))?, ["c"], "past the end: the last frame");
        assert_eq!(with_frames(&slide, 0..1, true).overlays.len(), 1);
        assert!(with_frames(&slide, 0..1, false).overlays.is_empty());
        Ok(())
    }

    #[test]
    fn test_program_path_accepts_only_json_files() -> Result<(), Box<dyn std::error::Error>> {
        program_path(std::path::Path::new("/talks/track.JSON"))?;
        let ssh_key = program_path(std::path::Path::new("/Users/x/.ssh/id_rsa"));
        assert!(matches!(ssh_key, Err(CommandError::ProgramNotJson)), "got {ssh_key:?}");
        let no_extension = program_path(std::path::Path::new("/talks/track"));
        assert!(matches!(no_extension, Err(CommandError::ProgramNotJson)), "got {no_extension:?}");
        Ok(())
    }

    #[test]
    fn test_splash_image_bytes_reads_pictures_and_refuses_other_files() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("splash-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let picture = dir.join("sponsor.JPG");
        std::fs::write(&picture, b"jpeg bytes")?;
        let secret = dir.join("notes.txt");
        std::fs::write(&secret, b"secret")?;

        let bytes = splash_image_bytes(&picture)?;
        let refused = splash_image_bytes(&secret);
        std::fs::remove_dir_all(&dir)?;

        assert_eq!(bytes, b"jpeg bytes");
        assert!(matches!(refused, Err(CommandError::NotAnImage)), "got {refused:?}");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn test_spawn_blocking_keeps_the_executor_free_during_cpu_bound_work() -> Result<(), Box<dyn std::error::Error>> {
        // Reproduces the real bug: open_presentation was a plain `fn`, so a
        // real 68-slide PDF's render work (37s in a debug build) ran inline
        // on the command-dispatch path, freezing the whole app (macOS shows
        // the beachball) for the entire duration. The fix wraps the
        // CPU-bound work in spawn_blocking.
        //
        // On a single-worker-thread runtime, the async side can only run
        // *while* the blocking work is in progress if that work is truly
        // off-thread. So the blocking work waits for a signal only the async
        // side sends: off-thread it arrives at once; inline it never could,
        // and the test hangs. No wall-clock margins, so a loaded machine
        // cannot fail it.
        let (signal, wait) = std::sync::mpsc::channel::<()>();
        let heavy = tauri::async_runtime::spawn_blocking(move || wait.recv().is_ok());
        let other_task = async move {
            tokio::task::yield_now().await;
            signal.send(())
        };

        let (signalled, sent) = tokio::join!(heavy, other_task);

        sent?;
        assert!(signalled?, "spawn_blocking isn't keeping the executor free: the other task never ran");
        Ok(())
    }
}
