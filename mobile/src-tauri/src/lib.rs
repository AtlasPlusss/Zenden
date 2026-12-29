//! Zenden phone app: a Tauri shell around the native receiver plugin.

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("Zenden could not start its window");
}
