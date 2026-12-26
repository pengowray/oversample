mod alsa_sources;
mod android_inputs;
mod close_warning;
mod cmd_annotations;
mod cmd_audio_files;
mod cmd_denoise;
mod cmd_file_edit;
mod cmd_google;
mod cmd_mic;
mod cmd_models;
mod cmd_noise_presets;
mod cmd_recording_folder;
mod cmd_recover;
mod cmd_save;
mod cmd_stop;
mod cmd_usb;
#[cfg(desktop)]
mod google_auth;
mod ipc_bytes;
mod lost_sound;
mod recording;
mod recovery;
mod save_folder;
mod tls;
mod usb_audio;
mod xc;
// Compiled only under `cargo test`: cross-checks the plugin command registry
// (shared with build.rs via include!) against default.json + Kotlin @Command names.
#[cfg(test)]
mod plugin_commands;

use recording::MicState;
use std::sync::Mutex;
use tauri::Manager;
use usb_audio::UsbStreamState;

pub(crate) type MicMutex = Mutex<Option<MicState>>;
pub(crate) type UsbStreamMutex = Mutex<Option<UsbStreamState>>;
/// To-memory recording samples stashed by `stop_recording` for the frontend to
/// fetch as raw bytes via `mic_take_recorded_samples` (rather than an inline JSON
/// array).
pub(crate) type RecordedMemoryMutex = Mutex<Vec<f32>>;

/// Maximizes the main window when it is larger than the screen's work area
/// (the screen less the taskbar). The window opens at 1280 x 800, which on a
/// 1280 x 800 screen leaves the bar with Play and Record under the taskbar.
#[cfg(desktop)]
fn fit_window_to_screen(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let (Ok(Some(monitor)), Ok(size)) = (window.current_monitor(), window.outer_size()) else {
        return;
    };
    let area = monitor.work_area().size;
    if size.width > area.width || size.height > area.height {
        let _ = window.maximize();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri::plugin::Builder::<_, ()>::new("usb-audio").build())
        .plugin(tauri::plugin::Builder::<_, ()>::new("media-store").build())
        .plugin(tauri::plugin::Builder::<_, ()>::new("geolocation").build())
        .plugin(tauri::plugin::Builder::<_, ()>::new("audio-service").build())
        .plugin(tauri::plugin::Builder::<_, ()>::new("google-auth").build())
        .plugin(tauri::plugin::Builder::<_, ()>::new("drive-uploads").build())
        .manage(Mutex::new(None::<MicState>))
        .manage(Mutex::new(None::<UsbStreamState>))
        .manage(Mutex::new(Vec::<f32>::new()))
        .manage(cmd_save::SaveFiles::default())
        .manage(cmd_denoise::CopyDirs::default())
        .manage(close_warning::CloseWarning::default())
        .manage(cmd_stop::Saves::default())
        .manage(cmd_stop::KeptParts::default())
        // Desktop: ask before the window closes while a recording is not
        // saved (close_warning.rs).
        .on_window_event(|_window, _event| {
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = _event {
                close_warning::on_close_requested(_window, api);
            }
        })
        .setup(|app| {
            let cache_root = app
                .path()
                .app_data_dir()
                .map(|d| d.join("xc-cache"))
                .unwrap_or_else(|_| std::path::PathBuf::from("xc-cache"));
            let _ = std::fs::create_dir_all(&cache_root);
            // Stays here, on the thread Android starts the app on: it is a
            // few JNI calls, and has only been tried from this thread.
            tls::init_platform_verifier();
            app.manage(Mutex::new(xc::XcState::new(cache_root)));
            #[cfg(desktop)]
            fit_window_to_screen(app);
            Ok(())
        })
        // Debug builds only: run the JavaScript in OVERSAMPLE_DEV_EVAL after each page
        // load, for trying things in the real webview (WebKitGTK has no WebDriver
        // here). E.g. `window.__oversample_classifier.download("perch")`.
        .on_page_load(|webview, payload| {
            if cfg!(debug_assertions) && payload.event() == tauri::webview::PageLoadEvent::Finished
            {
                if let Ok(js) = std::env::var("OVERSAMPLE_DEV_EVAL") {
                    let _ = webview.eval(js);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            cmd_mic::mic_open,
            cmd_mic::mic_close,
            cmd_mic::mic_start_recording,
            cmd_stop::stop_recording,
            cmd_stop::shared_copy_is_visible,
            cmd_mic::mic_set_listening,
            cmd_mic::mic_pull_audio,
            cmd_mic::mic_take_recorded_samples,
            cmd_mic::mic_get_status,
            cmd_mic::mic_list_devices,
            cmd_mic::mic_cards_state,
            cmd_recover::mic_recover_recordings,
            cmd_recover::app_folder_recordings,
            cmd_recover::copy_to_shared_storage,
            cmd_recover::delete_app_folder_recording,
            cmd_audio_files::read_file_bytes,
            cmd_audio_files::read_file_range,
            cmd_audio_files::read_fd_range,
            cmd_audio_files::file_size,
            cmd_file_edit::guano_set_te,
            cmd_file_edit::file_edit_undo,
            cmd_save::save_open_dialog,
            cmd_save::save_open_recording,
            cmd_save::save_adopt_fd,
            cmd_save::save_write,
            cmd_save::save_close,
            cmd_save::save_discard,
            xc::xc_set_api_key,
            xc::xc_get_api_key,
            xc::xc_delete_api_key,
            xc::xc_browse_group,
            xc::xc_refresh_taxonomy,
            xc::xc_taxonomy_age,
            xc::xc_search,
            xc::xc_species_recordings,
            xc::xc_download,
            xc::xc_is_cached,
            cmd_usb::usb_start_stream,
            cmd_usb::usb_stop_stream,
            cmd_usb::usb_start_recording,
            cmd_usb::usb_stream_status,
            cmd_noise_presets::save_noise_preset,
            cmd_noise_presets::load_noise_preset,
            cmd_noise_presets::list_noise_presets,
            cmd_noise_presets::delete_noise_preset,
            cmd_annotations::read_sidecar,
            cmd_annotations::write_sidecar,
            cmd_annotations::read_central_annotations,
            cmd_annotations::write_central_annotations,
            cmd_annotations::list_central_annotations,
            cmd_annotations::delete_central_annotations,
            cmd_annotations::read_folder_settings,
            cmd_annotations::set_folder_annotations_beside,
            cmd_annotations::export_annotations_file,
            cmd_annotations::open_file_dialog,
            cmd_models::models_sizes,
            cmd_models::models_download,
            cmd_models::models_read,
            cmd_models::models_delete,
            cmd_denoise::denoise_copy_write,
            cmd_denoise::denoise_copy_commit,
            cmd_denoise::denoise_copy_discard,
            cmd_recording_folder::recording_folder_get,
            cmd_recording_folder::recording_folder_choose,
            cmd_recording_folder::recording_folder_reset,
            cmd_recording_folder::open_containing_folder,
            cmd_google::google_status,
            cmd_google::google_sign_in,
            cmd_google::google_sign_in_cancel,
            cmd_google::google_access_token,
            cmd_google::google_sign_out,
            close_warning::set_unsaved_recordings,
            device_info,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, _event| {
            // The window has closed. A recording that is being saved gets its file
            // first, or else it would be there only after the next start.
            #[cfg(desktop)]
            if let tauri::RunEvent::Exit = _event {
                _app.state::<cmd_stop::Saves>().wait(cmd_stop::SAVE_LIMIT);
            }
        });
}

/// Native device / OS info for the benchmark report (cross-platform, std-only —
/// the build-target OS/arch is more reliable than parsing the webview UA, and on
/// desktop the UA carries no useful detail). On Android the model + OS version
/// already come through the webview user-agent, so we don't reach for JNI here.
#[derive(serde::Serialize)]
struct DeviceInfo {
    os: String,
    arch: String,
    family: String,
}

#[tauri::command]
fn device_info() -> DeviceInfo {
    DeviceInfo {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        family: std::env::consts::FAMILY.to_string(),
    }
}
