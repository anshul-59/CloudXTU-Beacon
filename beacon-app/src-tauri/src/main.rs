#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use beacon_core::{scan_with, Device, ScanConfig};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

/// The fleet secret lives in memory. It is written to disk only when the
/// person ticks "Remember on this computer", and it is never sent back to
/// the window.
#[derive(Default)]
struct AppState {
    secret: Mutex<String>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Settings {
    /// Extra address ranges (other VLANs), e.g. "10.20.0.0/24".
    ranges: Vec<String>,
    refresh_secs: u64,
    port: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self { ranges: vec![], refresh_secs: 5, port: 47117 }
    }
}

#[derive(Serialize)]
struct Status {
    unlocked: bool,
    remembered: bool,
}

fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(config_dir(app)?.join("settings.json"))
}

fn secret_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(config_dir(app)?.join("secret.key"))
}

fn load_settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_secret(path: &PathBuf, secret: &str) -> Result<(), String> {
    fs::write(path, secret).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[tauri::command]
fn app_status(app: AppHandle, state: State<'_, AppState>) -> Status {
    let mut mem = state.secret.lock().unwrap();
    let remembered = secret_path(&app).map(|p| p.exists()).unwrap_or(false);
    if mem.is_empty() && remembered {
        if let Ok(s) = fs::read_to_string(secret_path(&app).unwrap()) {
            *mem = s.trim().to_string();
        }
    }
    Status { unlocked: !mem.is_empty(), remembered }
}

#[tauri::command]
fn unlock(app: AppHandle, state: State<'_, AppState>, secret: String, remember: bool) -> Result<(), String> {
    let secret = secret.trim().to_string();
    if secret.is_empty() {
        return Err("Enter the fleet secret.".into());
    }
    let path = secret_path(&app)?;
    if remember {
        write_secret(&path, &secret)?;
    } else {
        let _ = fs::remove_file(&path);
    }
    *state.secret.lock().unwrap() = secret;
    Ok(())
}

#[tauri::command]
fn lock(app: AppHandle, state: State<'_, AppState>) {
    state.secret.lock().unwrap().clear();
    if let Ok(p) = secret_path(&app) {
        let _ = fs::remove_file(p);
    }
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Settings {
    load_settings(&app)
}

#[tauri::command]
fn save_settings(app: AppHandle, mut settings: Settings) -> Result<(), String> {
    settings.refresh_secs = settings.refresh_secs.clamp(3, 600);
    settings.ranges = settings.ranges.iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect();
    if settings.port == 0 {
        return Err("Port must be between 1 and 65535.".into());
    }
    for r in &settings.ranges {
        r.parse::<ipnet::IpNet>()
            .map_err(|_| format!("'{r}' is not a valid range. Use a form like 10.20.0.0/24"))?;
    }
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(settings_path(&app)?, json).map_err(|e| e.to_string())
}

/// Runs one scan. Each device is sent to the window as a `beacon-device` event the moment
/// it answers, so the list fills in live. The returned list (everything seen in this scan)
/// lets the window tell which devices have gone quiet.
#[tauri::command]
async fn scan_now(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<Device>, String> {
    let secret = state.secret.lock().unwrap().clone();
    if secret.is_empty() {
        return Err("Beacon is locked.".into());
    }
    let s = load_settings(&app);
    let mut cfg = ScanConfig::new(secret.into_bytes());
    cfg.port = s.port;
    cfg.ranges = s.ranges.iter().filter_map(|r| r.parse().ok()).collect();

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Device>();
    let emitter = app.clone();
    let forward = tauri::async_runtime::spawn(async move {
        while let Some(d) = rx.recv().await {
            let _ = emitter.emit("beacon-device", &d);
        }
    });
    let result = scan_with(&cfg, Some(tx)).await;
    let _ = forward.await;
    result.map_err(|e| format!("Scan failed: {e}"))
}

#[tauri::command]
fn open_device(app: AppHandle, url: String) -> Result<(), String> {
    if !url.starts_with("http://") {
        return Err("Only http:// device addresses can be opened.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Linux: an AppImage that is simply double-clicked is unknown to the desktop, so the
/// dock shows a generic icon. On each start Beacon registers itself for this user
/// (a menu entry and its icon under ~/.local/share; no admin rights). The entry
/// points at wherever the AppImage is now, so moving the file is fine.
#[cfg(target_os = "linux")]
fn register_desktop_entry() {
    const ICON_PNG: &[u8] = include_bytes!("../icons/128x128@2x.png");
    let Ok(appimage) = std::env::var("APPIMAGE") else { return }; // not run as an AppImage
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return };
    let apps = home.join(".local/share/applications");
    let icons = home.join(".local/share/icons/hicolor/256x256/apps");
    if fs::create_dir_all(&apps).is_err() || fs::create_dir_all(&icons).is_err() {
        return;
    }
    let icon = icons.join("com.meveic.beacon.png");
    if fs::read(&icon).ok().as_deref() != Some(ICON_PNG) {
        let _ = fs::write(&icon, ICON_PNG);
    }
    let exec = appimage.replace('\\', "\\\\").replace('"', "\\\"");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Beacon\nComment=Find MEVEIC devices on the network\n\
         Exec=\"{exec}\"\nIcon=com.meveic.beacon\nTerminal=false\nCategories=Network;Utility;\n\
         StartupWMClass=beacon\n"
    );
    let path = apps.join("com.meveic.beacon.desktop");
    if fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str()) {
        let _ = fs::write(&path, entry);
    }
}

fn main() {
    #[cfg(target_os = "linux")]
    register_desktop_entry();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            app_status,
            unlock,
            lock,
            get_settings,
            save_settings,
            scan_now,
            open_device
        ])
        .run(tauri::generate_context!())
        .expect("error while running Beacon");
}