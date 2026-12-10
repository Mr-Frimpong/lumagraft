//! Lumagraft desktop shell. All work happens in `lumagraft-core`, on this machine.
//! There is no updater, telemetry or licence check, and the webview's content
//! security policy forbids any network request.

mod api;
mod image;

pub use api::*;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(api::AppState::default())
        .invoke_handler(tauri::generate_handler![
            api::list_presets,
            api::load_clip,
            api::set_space,
            api::clear_clip,
            api::match_now,
            api::preview_at,
            api::set_strength,
            api::list_styles,
            api::set_style,
            api::set_halation,
            api::export_bundle,
            api::self_test,
            api::tool_status,
            api::launch_files,
            api::apply_in_resolve,
            api::resolve_clips,
            api::match_shots,
            api::apply_shots_in_resolve,
            api::reveal_capcut,
            api::reveal_path,
            api::set_others,
            api::send_to,
            api::library_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lumagraft");
}
