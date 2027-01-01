//! What an installer asks of the program before it replaces or removes it: to have the running app
//! quit. The app hangs up and unregisters first, which ending its process would not do.

use app_core::Language;

use crate::backend;
use crate::ui::i18n;

const QUIT_FOR_SETUP: &str = "--quit-for-setup";
/// With it nothing is asked: the installer shows no windows.
const QUIET: &str = "--quiet";
/// The installer may go ahead.
const GO_AHEAD: i32 = 0;
/// The user said no, or the app is still running.
const STOP: i32 = 1;

/// The exit code for the installer, if the program was started by one.
pub fn run_if_asked(args: impl Iterator<Item = String>) -> Option<i32> {
    let args: Vec<String> = args.collect();
    let asked = |name: &str| args.iter().any(|arg| arg == name);
    asked(QUIT_FOR_SETUP).then(|| quit_running_app(asked(QUIET)))
}

fn quit_running_app(quiet: bool) -> i32 {
    let Some(dir) = app_core::default_data_dir() else {
        return GO_AHEAD;
    };
    match backend::is_running(&dir) {
        Ok(false) => return GO_AHEAD,
        Ok(true) => {}
        Err(err) => {
            tracing::warn!(%err, "cannot tell whether the app is running");
            return GO_AHEAD;
        }
    }
    // In English, as the installer is.
    let question = i18n::strings(Language::default())
        .setup_close_question
        .replace("{app}", i18n::APP_NAME);
    if !quiet && !backend::file_dialog::confirm(i18n::APP_NAME, &question) {
        return STOP;
    }
    match backend::ask_to_quit(&dir) {
        Ok(()) => GO_AHEAD,
        Err(err) => {
            tracing::warn!(%err, "the running app did not quit");
            STOP
        }
    }
}
