//! Everything the web UI may ask the shell to do. No command touches files, tools
//! or the network. A new command also has to be listed in `build.rs` and granted
//! to a window in `capabilities/`.

use tauri::{AppHandle, Runtime};

use crate::main_window;

/// The UI has painted its first page.
#[tauri::command]
pub fn ui_ready<R: Runtime>(app: AppHandle<R>) {
    main_window::show_once(&app);
}
