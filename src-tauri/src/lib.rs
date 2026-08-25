mod commands;
mod deck;
mod pipeline;
mod presentation;
mod windows;

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(commands::SharedPresentation::default())
        .invoke_handler(tauri::generate_handler![
            greet,
            commands::open_presentation,
            commands::next_slide,
            commands::prev_slide,
            commands::go_to_slide,
            commands::get_deck_summary,
        ])
        .setup(|app| {
            windows::setup(&app.handle().clone())?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
