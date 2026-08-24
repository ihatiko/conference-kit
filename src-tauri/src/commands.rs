use crate::deck::Slide;
use crate::pipeline;
use crate::presentation::PresentationState;
use serde::Serialize;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};

#[derive(Serialize, Clone)]
pub struct SlideChangedPayload {
    pub current: Slide,
    pub next: Option<Slide>,
    pub current_index: usize,
    pub slide_count: usize,
    pub elapsed_seconds: u64,
}

pub type SharedPresentation = Mutex<Option<PresentationState>>;

fn payload(state: &PresentationState) -> SlideChangedPayload {
    SlideChangedPayload {
        current: state.current_slide().clone(),
        next: state.next_slide().cloned(),
        current_index: state.current_index(),
        slide_count: state.slide_count(),
        elapsed_seconds: state.elapsed_seconds(),
    }
}

fn emit_slide_changed(app: &AppHandle, payload: &SlideChangedPayload) -> Result<(), String> {
    app.emit("slide-changed", payload).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_presentation(
    path: String,
    app: AppHandle,
    state: State<SharedPresentation>,
) -> Result<SlideChangedPayload, String> {
    let deck = pipeline::convert(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
    let new_state = PresentationState::new(deck);
    let p = payload(&new_state);
    *state.lock().unwrap() = Some(new_state);
    emit_slide_changed(&app, &p)?;
    Ok(p)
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
pub fn get_deck_summary(state: State<SharedPresentation>) -> Result<Vec<Slide>, String> {
    let guard = state.lock().unwrap();
    let s = guard.as_ref().ok_or("no presentation open")?;
    Ok(s.deck_slides().to_vec())
}
