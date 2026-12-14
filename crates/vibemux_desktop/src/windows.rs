//! The app's windows.
//!
//! The windows are created in Rust, not from the config, so every one of
//! them gets the navigation guard.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::navigation::navigation_allowed;

/// Opens the main window: 1280 by 820, and never smaller than 900 by 600.
pub fn open_main_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    build_window(
        app,
        "main",
        "index.html",
        "VibeMux",
        (1280.0, 820.0),
        (900.0, 600.0),
    )
}

/// Opens (or focuses) a detached task window for `task_id` in `project_key`.
pub fn open_task_window(
    app: &AppHandle,
    project_key: &str,
    task_id: &str,
) -> tauri::Result<WebviewWindow> {
    let prefix: String = task_id.chars().take(8).collect();
    let label = format!("task_{prefix}");
    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.set_focus();
        return Ok(existing);
    }
    let route = format!("index.html#/task/{project_key}/{task_id}");
    let title = format!("Task {prefix} — VibeMux");
    build_window(app, &label, &route, &title, (760.0, 720.0), (520.0, 440.0))
}

fn build_window(
    app: &AppHandle,
    label: &str,
    route: &str,
    title: &str,
    size: (f64, f64),
    min_size: (f64, f64),
) -> tauri::Result<WebviewWindow> {
    let dev_url = tauri::is_dev()
        .then(|| app.config().build.dev_url.clone())
        .flatten();
    let allowed_dev_url = dev_url.clone();
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(route.into()))
        .title(title)
        .inner_size(size.0, size.1)
        .min_inner_size(min_size.0, min_size.1)
        .on_navigation(move |url| navigation_allowed(url, allowed_dev_url.as_ref()))
        .build()
}
