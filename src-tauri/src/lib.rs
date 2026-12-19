//! NOVA Video Downloader — desktop application layer (Tauri 2).
//!
//! GUI-facing logic lives here; all reusable logic lives in `nova-core`
//! (see crates/nova-core). This crate wires the manager, engines, database
//! and commands into the window runtime.

pub mod browser;
pub mod commands;
pub mod downloader;
pub mod logging;
pub mod paths;
pub mod state;
pub mod system;

use std::sync::{Arc, RwLock};

use nova_core::database::kv::KvStore;
use nova_core::database::Db;
use nova_core::settings::Settings;

use tauri::{Manager, WindowEvent};

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // A second launch focuses the existing window instead.
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            let app_handle = app.handle().clone();

            let paths = Arc::new(paths::resolve(&app_handle)?);
            let log_path = logging::init(&paths.logs_dir)?;
            tracing::info!("data dir: {}", paths.data_dir.display());

            let db = Arc::new(Db::open(&paths.db_path)?);
            let kv = KvStore::new(db.clone());
            let settings = Arc::new(RwLock::new(Settings::load(&kv)?));
            tracing::info!(
                "settings loaded: language={}, theme={}",
                settings.read().unwrap().language,
                settings.read().unwrap().theme
            );

            let manager = downloader::manager::DownloadManager::new(
                app_handle.clone(),
                db.clone(),
                settings.clone(),
                paths.clone(),
            );

            // Browser integration: loopback bridge + automatic first-run
            // preparation of the native host, extension folders and manifests.
            // A failure here must never prevent the app from starting.
            // Component/registry problems are reported per browser in the UI;
            // only a failure to bind the local bridge is fatal here.
            let browser = browser::BrowserService::new(app_handle.clone(), paths.clone())
                .map_err(|e| {
                    tracing::error!("browser integration initialization failed: {e}");
                    std::io::Error::new(std::io::ErrorKind::Other, e)
                })?;

            app.manage(state::AppState {
                db,
                kv,
                settings: settings.clone(),
                paths: paths.clone(),
                manager: manager.clone(),
                browser,
            });

            // Window behavior
            if let Some(window) = app.get_webview_window("main") {
                if settings.read().unwrap().start_minimized {
                    let _ = window.hide();
                }
            }

            // Keep the OS autostart entry in sync with the setting.
            {
                use tauri_plugin_autostart::ManagerExt as _;
                let auto = app.autolaunch();
                if settings.read().unwrap().autostart {
                    let _ = auto.enable();
                } else {
                    let _ = auto.disable();
                }
            }

            // Resume interrupted downloads from the previous session. A
            // missing session lock means the previous run ended abruptly
            // (power loss, crash, kill): restore interrupted jobs as paused
            // with their last checkpoint instead of silently restarting them.
            let session_lock = paths.resume_dir.join("session.lock");
            let unclean = !session_lock.exists();
            if unclean {
                tracing::warn!("previous session ended uncleanly — restoring paused downloads from checkpoints");
            }
            let _ = std::fs::write(&session_lock, format!("pid={} started={}\n", std::process::id(), nova_core::utils::now_iso()));
            manager.restore_on_startup(unclean);

            // Speed: drop expired analysis files and wake yt-dlp up in the
            // background so the first analysis is not slowed by the engine's
            // one-time unpacking / antivirus scan.
            {
                let cache_dir = paths.cache_dir.clone();
                let snapshot = settings.read().unwrap().clone();
                let paths_c = paths.clone();
                tauri::async_runtime::spawn(async move {
                    commands::analyze::prune_disk_cache(&cache_dir);
                    if let Some(engine) =
                        system::engines::find_engine(&snapshot, &paths_c, "yt-dlp")
                    {
                        downloader::ytdlp::warm_up(&engine).await;
                    }
                });
            }

            // Clipboard URL watcher (suggests, never auto-starts).
            system::clipboard::spawn_clipboard_watcher(app_handle.clone());

            let _ = log_path;
            tracing::info!("NOVA Video Downloader setup complete");
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Graceful shutdown: pause active downloads (partials kept),
                // then exit.
                api.prevent_close();
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(state) = app.try_state::<state::AppState>() {
                        state.manager.pause_all_for_shutdown();
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    // Mark the shutdown as clean only after the pause path had
                    // time to flush the final checkpoints to disk.
                    if let Some(state) = app.try_state::<state::AppState>() {
                        state.manager.mark_graceful_shutdown();
                    }
                    app.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::analyze::analyze_url,
            commands::analyze::prefetch_analysis,
            commands::analyze::quick_preview,
            commands::downloads::create_download,
            commands::downloads::list_downloads,
            commands::downloads::get_download,
            commands::downloads::pause_download,
            commands::downloads::resume_download,
            commands::downloads::cancel_download,
            commands::downloads::retry_download,
            commands::downloads::remove_download,
            commands::downloads::resolve_filename_conflict,
            commands::queue::queue_move,
            commands::queue::set_priority,
            commands::queue::queue_pause_all,
            commands::queue::queue_resume_all,
            commands::queue::queue_resume_paused,
            commands::queue::queue_start_all,
            commands::queue::queue_cancel_all,
            commands::history::get_history,
            commands::history::history_counts,
            commands::history::delete_history_record,
            commands::history::clear_history,
            commands::settings_cmd::get_settings,
            commands::settings_cmd::update_settings,
            commands::engines::engines_info,
            commands::engines::update_engine,
            commands::system::system_info,
            commands::system::choose_folder,
            commands::system::open_file_location,
            commands::system::open_file,
            commands::system::read_clipboard,
            commands::system::check_app_update,
            commands::browser::browser_status,
            commands::browser::browser_last_setup,
            commands::browser::browser_check_connection,
            commands::browser::browser_setup,
            commands::browser::browser_setup_all,
            commands::browser::browser_check_updates,
            commands::browser::browser_open_folder,
            commands::browser::browser_open_store,
            commands::browser::browser_copy_path,
            commands::browser::browser_remove,
            commands::browser::browser_pending_capture,
            commands::browser::browser_probe_capture,
            commands::browser::browser_capture_decide,
        ])
        .run(tauri::generate_context!())
        .expect("error while running NOVA Video Downloader");
}
