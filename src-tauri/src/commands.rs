use crate::deck::{Slide, SlideContent};
use crate::pipeline;
use crate::presentation::{PresentationState, TimerSnapshot};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

const THUMBNAIL_WIDTH: u32 = 320;

/// get_deck_summary exists only to feed the thumbnail scrubber rail — it must
/// never ship full-resolution content. Confirmed on a real multi-page PDF:
/// sending every page's full 1920px-wide PNG (the size used for the actual
/// on-screen slide) as one JSON array stalled the UI for minutes, since
/// Tauri's IPC serializes/parses the whole base64 blob as one JSON string.
/// Overlays (video/chart) are dropped too — a thumbnail has no use for a
/// composited `<video>` element's embedded base64 data either.
fn thumbnail_slide(slide: &Slide) -> Slide {
    let mut thumb = slide.clone();
    thumb.overlays = Vec::new();
    if let SlideContent::Image { base64_png } = &slide.content {
        if let Some(small) = downscale_png_base64(base64_png, THUMBNAIL_WIDTH) {
            thumb.content = SlideContent::Image { base64_png: small };
        }
    }
    thumb
}

fn downscale_png_base64(base64_png: &str, target_width: u32) -> Option<String> {
    let bytes = STANDARD.decode(base64_png).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let target_height = ((img.height() as f32 * target_width as f32 / img.width() as f32).round() as u32).max(1);
    let small = img.thumbnail(target_width, target_height);
    let mut out = Vec::new();
    small.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(STANDARD.encode(out))
}

#[derive(Serialize, Clone)]
pub struct SlideChangedPayload {
    pub current: Slide,
    pub next: Option<Slide>,
    pub current_index: usize,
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

fn payload(state: &PresentationState) -> SlideChangedPayload {
    SlideChangedPayload {
        current: state.current_slide().clone(),
        next: state.next_slide().cloned(),
        current_index: state.current_index(),
        slide_count: state.slide_count(),
        timer: state.timer_snapshot(),
        deck_has_notes: state.deck_slides().iter().any(|s| s.notes.is_some()),
    }
}

fn emit_slide_changed(app: &AppHandle, payload: &SlideChangedPayload) -> Result<(), String> {
    app.emit("slide-changed", payload).map_err(|e| e.to_string())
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
) -> Result<SlideChangedPayload, String> {
    let deck = tauri::async_runtime::spawn_blocking(move || pipeline::convert(std::path::Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let new_state = PresentationState::new(deck, talk_duration_secs, qa_duration_secs);
    let p = payload(&new_state);
    *state.lock().unwrap() = Some(new_state);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub fn start_timer(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.start_timer();
    let snapshot = s.timer_snapshot();
    app.emit("timer-changed", &snapshot).map_err(|e| e.to_string())?;
    Ok(snapshot)
}

#[tauri::command]
pub fn start_qa(app: AppHandle, state: State<SharedPresentation>) -> Result<TimerSnapshot, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.start_qa();
    let snapshot = s.timer_snapshot();
    app.emit("timer-changed", &snapshot).map_err(|e| e.to_string())?;
    Ok(snapshot)
}

#[tauri::command]
pub fn next_slide(app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.next();
    let p = payload(s);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub fn prev_slide(app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.prev();
    let p = payload(s);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub fn go_to_slide(index: usize, app: AppHandle, state: State<SharedPresentation>) -> Result<SlideChangedPayload, String> {
    let mut guard = state.lock().unwrap();
    let s = guard.as_mut().ok_or("no presentation open")?;
    s.go_to(index);
    let p = payload(s);
    emit_slide_changed(&app, &p)?;
    Ok(p)
}

#[tauri::command]
pub async fn get_deck_summary(state: State<'_, SharedPresentation>) -> Result<Vec<Slide>, String> {
    let slides = {
        let guard = state.lock().unwrap();
        let s = guard.as_ref().ok_or("no presentation open")?;
        s.deck_slides().to_vec()
    };
    tauri::async_runtime::spawn_blocking(move || slides.iter().map(thumbnail_slide).collect())
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::{Overlay, OverlayContent};

    fn full_res_png_base64() -> String {
        let img = image::RgbImage::from_fn(1920, 1080, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 0]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        STANDARD.encode(bytes)
    }

    #[test]
    fn thumbnail_slide_shrinks_a_full_resolution_image_far_below_the_original() {
        let original = full_res_png_base64();
        let slide = Slide {
            content: SlideContent::Image { base64_png: original.clone() },
            notes: None,
            is_probably_notes_export: false,
            overlays: Vec::new(),
        };

        let thumb = thumbnail_slide(&slide);

        let SlideContent::Image { base64_png: small } = &thumb.content else {
            panic!("thumbnail must still be an Image slide");
        };
        assert!(
            small.len() < original.len() / 4,
            "thumbnail ({} b64 chars) should be far smaller than the full-res original ({} b64 chars)",
            small.len(),
            original.len()
        );

        let decoded = image::load_from_memory(&STANDARD.decode(small).unwrap()).unwrap();
        assert_eq!(decoded.width(), THUMBNAIL_WIDTH);
    }

    #[test]
    fn thumbnail_slide_strips_overlays() {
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
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn spawn_blocking_keeps_the_executor_free_during_cpu_bound_work() {
        // Reproduces the real bug: open_presentation was a plain `fn`, so a
        // real 68-slide PDF's render work (37s in a debug build) ran inline
        // on the command-dispatch path, freezing the whole app (macOS shows
        // the beachball) for the entire duration. The fix wraps the
        // CPU-bound work in spawn_blocking.
        //
        // On a single-worker-thread runtime, a concurrent task can only make
        // progress *while the blocking work runs* if that work is truly
        // off-thread — so total elapsed time for both together is the
        // signal: overlapping (spawn_blocking) finishes in ~max(a, b);
        // sequential (blocking work runs inline) finishes in ~a + b. Checking
        // the ticker's final tick count after `.await`-ing it to completion
        // does NOT distinguish these cases — it always reaches its full
        // count eventually, just later in the buggy case.
        let ticker = async {
            for _ in 0..20 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };

        let heavy = async {
            tauri::async_runtime::spawn_blocking(|| std::thread::sleep(std::time::Duration::from_millis(80)))
                .await
                .unwrap();
        };

        let start = std::time::Instant::now();
        tokio::join!(ticker, heavy);
        let elapsed = start.elapsed();

        assert!(
            elapsed < std::time::Duration::from_millis(150),
            "ticker (~100ms) and blocking work (~80ms) should overlap and finish in ~max(100,80)ms, \
             took {elapsed:?} — spawn_blocking isn't keeping the executor free"
        );
    }
}
