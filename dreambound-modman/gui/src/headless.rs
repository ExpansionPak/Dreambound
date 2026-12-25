// what a launcher starts instead of our window

use modman_core::Paths;
use modman_core::install::Install;
use modman_core::prepare::{self, WrongDisc};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const FAILED: i32 = 1;
const NOT_SET_UP: i32 = 20;

// there may be nobody listening
fn line(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

/// unpacks the disc image, returns the exit code
pub fn prepare(install: Option<&Install>, image: Option<&Path>) -> i32 {
    let Some(install) = install else {
        line("Nowhere to set up. Use --install <folder>.");
        return FAILED;
    };
    match prepare::run(install, image, |at, text| line(&format!("progress {at:.2} {text}"))) {
        Ok(true) => line("progress 1 Ready to play"),
        Ok(false) => line("progress 1 Already set up"),
        Err(e) => {
            if let Some(wrong) = e.downcast_ref::<WrongDisc>() {
                line(&format!("wrong-input game {}", wrong.0.replace(['\r', '\n'], " ")));
            } else {
                line(&format!("{e:#}"));
            }
            return FAILED;
        }
    }
    0
}

/// starts the game and stays until it closes, returns its exit code
pub fn play(install: Option<&Install>) -> i32 {
    let Some(install) = install.filter(|i| i.disc_ready()) else {
        line("The disc isn't set up yet.");
        return NOT_SET_UP;
    };
    let paths = Paths::for_install(install);
    let status = match modman_core::launch_child(&paths).and_then(|mut c| Ok(c.wait()?)) {
        Ok(s) => s,
        Err(e) => {
            line(&format!("Couldn't start the game: {e:#}"));
            return FAILED;
        }
    };
    // an online match runs in a new process
    while modman_core::game_running(&paths) {
        std::thread::sleep(Duration::from_millis(500));
    }
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(FAILED)
}
