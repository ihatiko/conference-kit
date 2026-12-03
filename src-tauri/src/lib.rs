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
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init());

    #[cfg(feature = "wdio-e2e")]
    let builder = builder
        .plugin(tauri_plugin_wdio_webdriver::init())
        .plugin(tauri_plugin_wdio::init());

    builder
        .manage(commands::SharedPresentation::default())
        .invoke_handler(tauri::generate_handler![
            greet,
            commands::open_presentation,
            commands::next_slide,
            commands::prev_slide,
            commands::go_to_slide,
            commands::get_deck_summary,
            commands::start_timer,
            commands::start_qa,
            commands::web_deck_html,
            commands::set_web_clicks,
            commands::save_program,
            commands::load_program,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            // Positioning windows in `.setup()` races macOS's own window
            // construction (centering/default-size logic finishes after
            // setup() returns), silently clobbering our explicit
            // set_position/set_size calls. RunEvent::Ready fires once the
            // event loop is actually pumping, after that construction settles.
            if let tauri::RunEvent::Ready = event {
                let handle = app_handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    if let Err(e) = windows::setup(&handle) {
                        eprintln!("[presenter-kit] window setup failed: {e}");
                    }
                });
            }
        });
}
