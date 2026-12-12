// CPULON PC v0.1.0 — a tiny Windows browser (Tauri 2 + WebView2).
// Tabs are child webviews inside one window; the chrome (tab bar, address
// bar, downloads, settings) is the main window's own webview.
// Downloads are intercepted with on_download and sent straight to the
// folder the user picked — Downloads, or a USB drive, one tap.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use sysinfo::Disks;
use tauri::{Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl};

/// Height of the chrome (tab bar + toolbar) in logical pixels.
/// Tab webviews live below this line.
const CHROME_HEIGHT: f64 = 96.0;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Bookmark {
    title: String,
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistoryItem {
    title: String,
    url: String,
    #[serde(default)]
    at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Settings {
    download_target: Option<String>,
    bookmarks: Vec<Bookmark>,
    history: Vec<HistoryItem>,
}

struct AppState {
    settings: Mutex<Settings>,
    tab_counter: AtomicUsize,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            settings: Mutex::new(Settings::default()),
            tab_counter: AtomicUsize::new(0),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct UsbDrive {
    name: String,
    mount_point: String,
    free_space: u64,
    total_space: u64,
}

#[derive(Debug, Clone, Serialize)]
struct TabUpdated {
    label: String,
    url: String,
    title: String,
}

#[derive(Debug, Clone, Serialize)]
struct DownloadEvent {
    url: String,
    filename: String,
    path: String,
    success: bool,
}

fn settings_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("settings.json"))
}

fn load_settings(app: &tauri::AppHandle) -> Settings {
    let Some(path) = settings_path(app) else {
        return Settings::default();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Settings::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn save_settings(app: &tauri::AppHandle, settings: &Settings) {
    let Some(path) = settings_path(app) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(settings) {
        let _ = std::fs::write(&path, text);
    }
}

fn content_rect(window: &tauri::Window, chrome_height: f64) -> Result<(f64, f64, f64, f64), String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let height = (size.height - chrome_height).max(100.0);
    Ok((0.0, chrome_height, size.width, height))
}

fn layout_webview(
    window: &tauri::Window,
    webview: &tauri::Webview,
    chrome_height: f64,
) -> Result<(), String> {
    let (x, y, w, h) = content_rect(window, chrome_height)?;
    webview
        .set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    webview
        .set_size(LogicalSize::new(w, h))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn clean_filename(url: &url::Url) -> String {
    let raw = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .unwrap_or("")
        .to_string();
    let decoded = raw.replace("%20", " ").replace("%2B", "+");
    let mut name: String = decoded
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    name = name.trim().trim_matches('.').to_string();
    if name.is_empty() {
        name = "download".to_string();
    }
    // Never let a filename escape the folder.
    if name.contains("..") {
        name = name.replace("..", "_");
    }
    name
}

fn unique_path(dir: &PathBuf, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let stem = PathBuf::from(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".to_string());
    let ext = PathBuf::from(filename)
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..100 {
        let next = dir.join(format!("{} ({}){}", stem, i, ext));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{}-{}.{}", stem, std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0), ext.trim_start_matches('.')))
}

fn download_dir_for(app: &tauri::AppHandle) -> PathBuf {
    let state = app.state::<AppState>();
    let settings = state.settings.lock().unwrap();
    if let Some(target) = &settings.download_target {
        let p = PathBuf::from(target);
        if p.is_dir() {
            return p;
        }
    }
    app.path()
        .download_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
}

// ---- tab commands (async: creating webviews on Windows must not run in a
// synchronous command, see the WebView2 deadlock note in Tauri's docs) ----

#[tauri::command]
async fn create_tab(
    app: tauri::AppHandle,
    url: String,
    chrome_height: f64,
) -> Result<String, String> {
    let n = app
        .state::<AppState>()
        .tab_counter
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    let label = format!("tab-{}", n);
    let window = app.get_window("main").ok_or("main window missing")?;
    let (x, y, w, h) = content_rect(&window, chrome_height)?;

    let webview_url = if url == "cpulon:start" {
        WebviewUrl::App("start.html".into())
    } else {
        let parsed: url::Url = url.parse().map_err(|_| format!("bad url: {}", url))?;
        WebviewUrl::External(parsed)
    };

    let app_for_nav = app.clone();
    let label_for_nav = label.clone();
    let app_for_title = app.clone();
    let label_for_title = label.clone();

    let builder = tauri::webview::WebviewBuilder::new(label.clone(), webview_url)
        .on_navigation(move |nav_url| {
            let _ = app_for_nav.emit_to(
                "main",
                "tab-updated",
                TabUpdated {
                    label: label_for_nav.clone(),
                    url: nav_url.to_string(),
                    title: String::new(),
                },
            );
            true
        })
        .on_document_title_changed(move |_webview, title| {
            let _ = app_for_title.emit_to(
                "main",
                "tab-updated",
                TabUpdated {
                    label: label_for_title.clone(),
                    url: String::new(),
                    title,
                },
            );
        })
        .on_download(move |webview, event| {
            let app_handle = webview.app_handle();
            match event {
                tauri::webview::DownloadEvent::Requested { url, destination } => {
                    let filename = clean_filename(&url);
                    let dir = download_dir_for(&app_handle);
                    let path = unique_path(&dir, &filename);
                    *destination = path.clone();
                    let _ = app_handle.emit_to(
                        "main",
                        "download-started",
                        DownloadEvent {
                            url: url.to_string(),
                            filename,
                            path: path.to_string_lossy().into_owned(),
                            success: true,
                        },
                    );
                }
                tauri::webview::DownloadEvent::Finished {
                    url,
                    path,
                    success,
                } => {
                    let _ = app_handle.emit_to(
                        "main",
                        "download-finished",
                        DownloadEvent {
                            url: url.to_string(),
                            filename: path
                                .as_ref()
                                .map(|p| {
                                    p.file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                        .unwrap_or_default()
                                })
                                .unwrap_or_default(),
                            path: path
                                .as_ref()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            success,
                        },
                    );
                }
                _ => (),
            }
            true
        });

    // Hide the other tabs, then add the new one on top.
    for wv in app.webviews().values() {
        if wv.label().starts_with("tab-") {
            let _ = wv.hide();
        }
    }
    let webview = window
        .add_child(
            builder,
            LogicalPosition::new(x, y),
            LogicalSize::new(w, h),
        )
        .map_err(|e| e.to_string())?;
    let _ = webview.set_focus();
    Ok(label)
}

#[tauri::command]
async fn switch_tab(app: tauri::AppHandle, label: String) -> Result<(), String> {
    let window = app.get_window("main").ok_or("main window missing")?;
    for wv in app.webviews().values() {
        if !wv.label().starts_with("tab-") {
            continue;
        }
        if wv.label() == label {
            wv.show().map_err(|e| e.to_string())?;
            layout_webview(&window, wv, CHROME_HEIGHT)?;
            let _ = wv.set_focus();
        } else {
            let _ = wv.hide();
        }
    }
    Ok(())
}

#[tauri::command]
async fn close_tab(app: tauri::AppHandle, label: String) -> Result<(), String> {
    if let Some(wv) = app.get_webview(&label) {
        wv.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn navigate_tab(app: tauri::AppHandle, label: String, url: String) -> Result<(), String> {
    let wv = app.get_webview(&label).ok_or("no such tab")?;
    let parsed: url::Url = url.parse().map_err(|_| format!("bad url: {}", url))?;
    wv.navigate(parsed).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
async fn tab_back(app: tauri::AppHandle, label: String) -> Result<(), String> {
    let wv = app.get_webview(&label).ok_or("no such tab")?;
    wv.eval("history.back()").map_err(|e| e.to_string())
}

#[tauri::command]
async fn tab_forward(app: tauri::AppHandle, label: String) -> Result<(), String> {
    let wv = app.get_webview(&label).ok_or("no such tab")?;
    wv.eval("history.forward()").map_err(|e| e.to_string())
}

#[tauri::command]
async fn tab_reload(app: tauri::AppHandle, label: String) -> Result<(), String> {
    let wv = app.get_webview(&label).ok_or("no such tab")?;
    wv.eval("location.reload()").map_err(|e| e.to_string())
}

#[tauri::command]
async fn layout_tabs(app: tauri::AppHandle, chrome_height: f64) -> Result<(), String> {
    let window = app.get_window("main").ok_or("main window missing")?;
    for wv in app.webviews().values() {
        if wv.label().starts_with("tab-") {
            // Only the visible one needs exact bounds, but setting all is cheap.
            layout_webview(&window, wv, chrome_height)?;
        }
    }
    Ok(())
}

// ---- downloads / drives ----

#[tauri::command]
fn list_usb_drives() -> Vec<UsbDrive> {
    let disks = Disks::new_with_refreshed_list();
    let mut out: Vec<UsbDrive> = disks
        .iter()
        .filter(|d| d.is_removable())
        .map(|d| UsbDrive {
            name: d.name().to_string_lossy().into_owned(),
            mount_point: d.mount_point().to_string_lossy().into_owned(),
            free_space: d.available_space(),
            total_space: d.total_space(),
        })
        .collect();
    out.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    out
}

#[tauri::command]
fn get_downloads_dir(app: tauri::AppHandle) -> String {
    app.path()
        .download_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[tauri::command]
fn get_download_target(app: tauri::AppHandle) -> String {
    download_dir_for(&app).to_string_lossy().into_owned()
}

#[tauri::command]
fn set_download_target(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    if !p.is_dir() {
        return Err("that folder does not exist".to_string());
    }
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    settings.download_target = Some(path);
    save_settings(&app, &settings);
    Ok(())
}

// ---- bookmarks & history ----

#[tauri::command]
fn get_bookmarks(app: tauri::AppHandle) -> Vec<Bookmark> {
    app.state::<AppState>()
        .settings
        .lock()
        .unwrap()
        .bookmarks
        .clone()
}

#[tauri::command]
fn add_bookmark(app: tauri::AppHandle, title: String, url: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    if !settings.bookmarks.iter().any(|b| b.url == url) {
        settings.bookmarks.push(Bookmark { title, url });
    }
    save_settings(&app, &settings);
    Ok(())
}

#[tauri::command]
fn remove_bookmark(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    settings.bookmarks.retain(|b| b.url != url);
    save_settings(&app, &settings);
    Ok(())
}

#[tauri::command]
fn get_history(app: tauri::AppHandle) -> Vec<HistoryItem> {
    app.state::<AppState>()
        .settings
        .lock()
        .unwrap()
        .history
        .clone()
}

#[tauri::command]
fn add_history(app: tauri::AppHandle, title: String, url: String) -> Result<(), String> {
    if url.starts_with("cpulon:") || url.is_empty() {
        return Ok(());
    }
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    settings.history.retain(|h| h.url != url);
    settings.history.insert(
        0,
        HistoryItem {
            title,
            url,
            at: String::new(),
        },
    );
    settings.history.truncate(100);
    save_settings(&app, &settings);
    Ok(())
}

#[tauri::command]
fn clear_history(app: tauri::AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut settings = state.settings.lock().unwrap();
    settings.history.clear();
    save_settings(&app, &settings);
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .setup(|app| {
            let settings = load_settings(app.handle());
            let state = app.state::<AppState>();
            *state.settings.lock().unwrap() = settings;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            create_tab,
            switch_tab,
            close_tab,
            navigate_tab,
            tab_back,
            tab_forward,
            tab_reload,
            layout_tabs,
            list_usb_drives,
            get_downloads_dir,
            get_download_target,
            set_download_target,
            get_bookmarks,
            add_bookmark,
            remove_bookmark,
            get_history,
            add_history,
            clear_history
        ])
        .run(tauri::generate_context!())
        .expect("error while running CPULON");
}
