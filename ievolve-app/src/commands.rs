//! Everything the web UI may ask the shell to do. No command touches files, tools
//! or the network. A new command also has to be listed in `build.rs` and granted
//! to a window in `capabilities/`.

use tauri::{AppHandle, Manager, Runtime, State, WebviewWindow};

use crate::{
    main_window::{self, APPROVAL, SPLASH, TRAY},
    startup::{self, Step},
    tray,
};

/// The first paint and later language changes share this main-only signal.
#[tauri::command]
pub fn ui_ready<R: Runtime>(app: AppHandle<R>, locale: Option<String>) {
    if let Some(locale) = locale {
        tray::set_language(&app, &locale);
    }
    startup::advance(&app, Step::UiReady);
}

// The general window show/close permissions also accept other window labels.
// Keep the small webviews limited to these fixed targets and their own handles.
#[tauri::command]
pub fn show_splash<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    main_window::focus(&app, SPLASH).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn splash_finished<R: Runtime>(app: AppHandle<R>) {
    startup::advance(&app, Step::SplashFinished);
}

#[tauri::command]
pub fn show_main<R: Runtime>(window: WebviewWindow<R>) {
    let _ = window.hide();
    startup::advance(window.app_handle(), Step::Reopen);
}

#[tauri::command]
pub fn show_approval<R: Runtime>(window: WebviewWindow<R>) -> Result<(), String> {
    main_window::focus(window.app_handle(), APPROVAL).map_err(|e| e.to_string())?;
    if window.label() == TRAY {
        let _ = window.hide();
    }
    Ok(())
}

#[tauri::command]
pub fn dismiss<R: Runtime>(window: WebviewWindow<R>) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

/// The test runtime has no process to exit.
pub struct Exit<R: Runtime>(pub fn(&AppHandle<R>));

#[tauri::command]
pub fn quit<R: Runtime>(app: AppHandle<R>, exit: State<'_, Exit<R>>) {
    (exit.0)(&app);
}
