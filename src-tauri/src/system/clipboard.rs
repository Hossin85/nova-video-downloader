//! System-level helpers: clipboard URL watcher.

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;

use nova_core::security::url::extract_url_from_text;

/// Poll the clipboard and emit `nova://clipboard` whenever a **new** valid
/// URL appears (never auto-starts a download — the UI only suggests it).
///
/// Polling every half second keeps the suggestion practically instant while
/// staying cheap: a clipboard read is a single in-process Win32 call.
pub fn spawn_clipboard_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_emitted: Option<String> = None;
        let mut last_raw: Option<String> = None;
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(500));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let Some(state) = app.try_state::<crate::state::AppState>() else { continue };
            let monitor = state.settings.read().unwrap().clipboard_monitor;
            if !monitor {
                continue;
            }
            let text = match app.clipboard().read_text() {
                Ok(t) => t,
                Err(_) => continue,
            };
            // Skip redundant scans while the clipboard still holds the exact
            // same text.
            if last_raw.as_deref() == Some(text.as_str()) {
                continue;
            }
            last_raw = Some(text.clone());

            match extract_url_from_text(&text) {
                Some(raw) => {
                    if last_emitted.as_deref() != Some(raw.as_str()) {
                        last_emitted = Some(raw.clone());
                        let _ = app.emit("nova://clipboard", serde_json::json!({ "url": raw }));
                        tracing::info!("clipboard: new URL detected");
                    }
                }
                None => {
                    // Copying regular text means the same link can be copied
                    // again later and still trigger a fresh suggestion.
                    last_emitted = None;
                }
            }
        }
    });
}
