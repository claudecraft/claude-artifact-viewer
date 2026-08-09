use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

/// The update found by the launch check, parked until the user clicks Install.
pub struct PendingUpdate(pub Mutex<Option<Update>>);

/// Once per launch, un-awaited, after setup — mirrors CheckForUpdateAsync:
/// opt-out via the `checkForUpdates` setting, `lastUpdateCheck` recorded.
pub fn check_on_launch(app: &AppHandle) {
    let app_data = app.state::<crate::state::Dirs>().app_data.clone();
    if crate::settings::load_setting(&app_data, "checkForUpdates").as_deref() == Some("false") {
        return;
    }
    crate::settings::save_setting(
        &app_data,
        "lastUpdateCheck",
        &crate::settings::iso(&chrono::Local::now()),
    );

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        eprintln!("[update] checking for updates…");
        let updater = match app.updater() {
            Ok(u) => u,
            Err(e) => {
                eprintln!("[update] updater unavailable: {e}");
                return;
            }
        };
        // Endpoint order: the beta-latest rolling release first (404s once
        // retired), then the stable latest.json. Failures don't nag the user
        // (an offline launch is normal) but do reach stderr for diagnosis.
        let checked = updater.check().await;
        if let Err(e) = &checked {
            eprintln!("[update] check failed: {e}");
        }
        if let Ok(Some(update)) = checked {
            let payload = serde_json::json!({
                "version": update.version,
                "notes": update.body.clone().unwrap_or_default(),
            });
            *app.state::<PendingUpdate>().0.lock().unwrap() = Some(update);
            let _ = app.emit("update-available", payload);
            // Test hook: the banner's Install click can't be scripted, but the
            // same path can be driven end-to-end by the smoke tests.
            if std::env::var("AV_UPDATE_AUTOINSTALL").is_ok() {
                let _ = install_update(app.clone()).await;
            }
        }
    });
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = app
        .state::<PendingUpdate>()
        .0
        .lock()
        .unwrap()
        .take()
        .ok_or("no update pending")?;

    let progress_app = app.clone();
    let mut received: u64 = 0;
    update
        .download_and_install(
            move |chunk, total| {
                received += chunk as u64;
                let _ = progress_app.emit(
                    "update-progress",
                    serde_json::json!({
                        "receivedMb": received as f64 / 1_048_576.0,
                        "totalMb": total.map(|t| t as f64 / 1_048_576.0),
                    }),
                );
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;

    // The plugin has verified the minisign signature and swapped the bundle;
    // hand the session over to the new build.
    app.restart();
}

#[tauri::command]
pub fn open_releases() -> Result<(), String> {
    tauri_plugin_opener::open_url(
        "https://github.com/claudecraft/claude-artifact-viewer/releases",
        None::<String>,
    )
    .map_err(|e| e.to_string())
}
