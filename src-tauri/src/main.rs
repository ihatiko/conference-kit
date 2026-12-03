//! The presenter-kit app binary: hands off to the library's `run`.

// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> tauri::Result<()> {
    presenter_kit_lib::run()
}
