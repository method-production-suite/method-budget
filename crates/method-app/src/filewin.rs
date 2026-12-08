//! The system's Open and Save windows. Every one is shown from here, so that
//! on a Mac the Edit menu suits it while it is up.
//!
//! A system text box (the Save window's name box) takes Command-A, Command-Z
//! and the rest from the menu bar, and the app's own Undo, Redo and Select All
//! act on the budget instead. So while a file window has the keyboard, the
//! system's own Edit items stand in for the app's (`menu::edit_for_file_window`).
//! Clicking another of the app's windows meanwhile brings the app's back.
//!
//! All of these block until the window is answered: never on the main thread.

use std::sync::atomic::{AtomicUsize, Ordering};

use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use tauri_plugin_dialog::{FileDialogBuilder, FilePath};

/// How many file windows are up (the app's windows can each have one).
static UP: AtomicUsize = AtomicUsize::new(0);

/// A file window is up for as long as this lives.
struct Up<R: Runtime>(AppHandle<R>);

impl<R: Runtime> Up<R> {
    fn new(window: &WebviewWindow<R>) -> Up<R> {
        UP.fetch_add(1, Ordering::SeqCst);
        let app = window.app_handle().clone();
        choose_edit_menu(&app);
        Up(app)
    }
}

impl<R: Runtime> Drop for Up<R> {
    fn drop(&mut self) {
        UP.fetch_sub(1, Ordering::SeqCst);
        choose_edit_menu(&self.0);
    }
}

/// One of the app's windows got or lost the keyboard.
pub fn on_focus_change<R: Runtime>(app: &AppHandle<R>) {
    if UP.load(Ordering::SeqCst) > 0 {
        choose_edit_menu(app);
    }
}

#[cfg(target_os = "macos")]
fn choose_edit_menu<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let up = UP.load(Ordering::SeqCst) > 0;
        let system = up && !crate::tools::app_in_front(&handle);
        let _ = crate::menu::edit_for_file_window(&handle, system);
    });
}

/// Windows and Linux file windows take no keys from the app's menus.
#[cfg(not(target_os = "macos"))]
fn choose_edit_menu<R: Runtime>(_: &AppHandle<R>) {}

pub fn save<R: Runtime>(w: &WebviewWindow<R>, dialog: FileDialogBuilder<R>) -> Option<FilePath> {
    let _up = Up::new(w);
    dialog.blocking_save_file()
}

pub fn pick_file<R: Runtime>(
    w: &WebviewWindow<R>,
    dialog: FileDialogBuilder<R>,
) -> Option<FilePath> {
    let _up = Up::new(w);
    dialog.blocking_pick_file()
}

pub fn pick_files<R: Runtime>(
    w: &WebviewWindow<R>,
    dialog: FileDialogBuilder<R>,
) -> Option<Vec<FilePath>> {
    let _up = Up::new(w);
    dialog.blocking_pick_files()
}

pub fn pick_folder<R: Runtime>(
    w: &WebviewWindow<R>,
    dialog: FileDialogBuilder<R>,
) -> Option<FilePath> {
    let _up = Up::new(w);
    dialog.blocking_pick_folder()
}
