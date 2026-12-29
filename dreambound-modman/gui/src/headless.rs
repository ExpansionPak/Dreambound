// what a launcher starts instead of our window

use modman_core::Paths;
use modman_core::install::{self, Install};
use modman_core::prepare::{self, WrongDisc};
use modman_core::remote;
use std::io::Write;
use std::path::Path;

// next to our program, not in every download
const STOCK_MODS: &str = "stock-mods";
const FAILED: i32 = 1;
const NOT_SET_UP: i32 = 20;

// there may be nobody listening
pub fn line(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

/// unpacks the disc image and installs the stock mods, returns the exit code
pub fn prepare(install: Option<&Install>, image: Option<&Path>) -> i32 {
    let Some(install) = install else {
        line("Nowhere to set up. Use --install <folder>.");
        return FAILED;
    };
    let stock_mods = install::exe_dir().unwrap_or_default().join(STOCK_MODS);
    match prepare::run(install, image, &stock_mods, |at, text| line(&format!("progress {at:.2} {text}"))) {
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

/// for our build: downloads the stock mods into a folder, prepare installs them from there. returns the exit code
pub fn fetch_stock_mods(to: &Path) -> i32 {
    remote::ship(to).map(|()| 0).unwrap_or_else(|e| {
        line(&format!("Couldn't get the stock mods: {e:#}"));
        FAILED
    })
}

/// updates our own mods, starts the game and stays until it closes, also through an online match, returns its exit code
/// without: mods to leave out this time, modlist.toml stays as it is
pub fn play(install: Option<&Install>, without: &[String]) -> i32 {
    let Some(install) = install.filter(|i| i.disc_ready()) else {
        line("The disc isn't set up yet.");
        return NOT_SET_UP;
    };
    if !without.is_empty() {
        // the game reads it, and a match gets it from the game. nothing else runs yet
        unsafe { std::env::set_var("DREAMBOUND_WITHOUT_MODS", without.join(",")) };
    }
    let paths = Paths::for_install(install);
    remote::update_stock(&paths.mods_dir, |text| line(&text));
    modman_core::session::play(&paths).unwrap_or_else(|e| {
        line(&format!("Couldn't start the game: {e:#}"));
        FAILED
    })
}
