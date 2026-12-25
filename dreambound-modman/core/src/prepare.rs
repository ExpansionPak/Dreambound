// the wizard's disc step without a window, for launchers

use crate::install::{Install, Progress, extract_disc, inspect_disc, is_data_dir};
use anyhow::{Context, Result, anyhow, bail};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

// written last, says which image the files are from
const STAMP: &str = "copy.txt";
const STAGING: &str = ".unpacking";
const LOCK: &str = ".lock";

/// the picked file can't be used, another one might
#[derive(Debug)]
pub struct WrongDisc(pub String);

impl std::fmt::Display for WrongDisc {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WrongDisc {}

fn stamp(image: &Path) -> Option<String> {
    let meta = fs::metadata(image).ok()?;
    let time = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(format!("{} {time}\n", meta.len()))
}

// without an image the files we have are fine
fn is_current(out: &Path, image: Option<&Path>) -> bool {
    let Ok(have) = fs::read_to_string(out.join(STAMP)) else { return false };
    is_data_dir(out) && image.and_then(stamp).is_none_or(|s| s == have)
}

/// unpacks the image, or does nothing when that's already done. true: it unpacked
pub fn run(install: &Install, image: Option<&Path>, say: impl Fn(f32, &str)) -> Result<bool> {
    let out = install.default_data_dir();
    let dir = out.parent().map(Path::to_path_buf).unwrap_or_default();
    fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
    // the os drops it when we get killed
    let lock = fs::File::create(dir.join(LOCK)).with_context(|| format!("can't write to {}", dir.display()))?;
    if lock.try_lock().is_err() {
        bail!("Dreambound is already being set up.");
    }
    let staging = dir.join(STAGING);
    clear(&staging)?;
    fs::create_dir_all(install.mods_dir())?;
    if is_current(&out, image) {
        if !install.disc_ready() {
            install.set_dvd_root(&out)?;
        }
        return Ok(false);
    }

    let image = image.ok_or_else(|| anyhow!("The unpacked game is missing. Pick your disc image again."))?;
    say(0.0, "Reading your disc");
    inspect_disc(image).map_err(|e| WrongDisc(e.to_string()))?;
    let done = unpack(image, &staging, &say).and_then(|()| {
        if let Some(s) = stamp(image) {
            fs::write(staging.join(STAMP), s)?;
        }
        clear(&out)?;
        fs::rename(&staging, &out).with_context(|| format!("can't write {}", out.display()))
    });
    if done.is_err() {
        let _ = clear(&staging);
    }
    done?;
    install.set_dvd_root(&out)?;
    Ok(true)
}

fn clear(dir: &PathBuf) -> Result<()> {
    if dir.exists() {
        fs::remove_dir_all(dir).with_context(|| format!("can't clear {}", dir.display()))?;
    }
    Ok(())
}

fn unpack(image: &Path, to: &Path, say: &impl Fn(f32, &str)) -> Result<()> {
    let progress = Progress::default();
    std::thread::scope(|s| {
        let job = s.spawn(|| extract_disc(image, to, &progress));
        let mut last = 0;
        while !job.is_finished() {
            std::thread::sleep(Duration::from_millis(100));
            let percent = (progress.fraction() * 99.0) as u32;
            if percent != last {
                last = percent;
                say(percent as f32 / 100.0, "Unpacking your disc");
            }
        }
        job.join().map_err(|_| anyhow!("Unpacking the disc crashed."))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dreambound-prepare-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(install: &Install, image: Option<&Path>, say: impl Fn(f32, &str)) -> Result<bool> {
        // a process another test starts can hold on to our lock until it's running
        for _ in 0..20 {
            match super::run(install, image, &say) {
                Err(e) if e.to_string().contains("already being set up") => std::thread::sleep(Duration::from_millis(20)),
                done => return done,
            }
        }
        super::run(install, image, &say)
    }

    fn unpacked(install: &Install, stamp: Option<&str>) {
        let out = install.default_data_dir();
        fs::create_dir_all(out.join("files")).unwrap();
        fs::create_dir_all(out.join("sys")).unwrap();
        fs::write(out.join("sys/fst.bin"), b"x").unwrap();
        if let Some(s) = stamp {
            fs::write(out.join(STAMP), s).unwrap();
        }
    }

    #[test]
    fn done_once_is_enough() {
        let root = folder("done");
        let install = Install::new(&root);
        let image = root.join("disc.iso");
        fs::write(&image, b"disc").unwrap();
        unpacked(&install, stamp(&image).as_deref());
        // a killed run
        let left = root.join("game").join(STAGING);
        fs::create_dir_all(left.join("files")).unwrap();
        assert!(!run(&install, Some(&image), |_, _| {}).unwrap());
        assert!(!left.exists());
        assert!(install.disc_ready());
        // the image is gone
        fs::remove_file(&image).unwrap();
        assert!(!run(&install, Some(&image), |_, _| {}).unwrap());
        assert!(!run(&install, None, |_, _| {}).unwrap());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn half_done_isnt_done() {
        let root = folder("half");
        let install = Install::new(&root);
        unpacked(&install, None);
        assert!(run(&install, None, |_, _| {}).is_err());
        // another file, and not a disc: what's there stays
        fs::write(install.default_data_dir().join(STAMP), "1 1\n").unwrap();
        let image = root.join("other.iso");
        fs::write(&image, b"not a disc").unwrap();
        assert!(run(&install, Some(&image), |_, _| {}).unwrap_err().is::<WrongDisc>());
        assert!(is_data_dir(&install.default_data_dir()));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn one_at_a_time() {
        let root = folder("lock");
        let install = Install::new(&root);
        unpacked(&install, Some("1 1\n"));
        let lock = fs::File::create(root.join("game").join(LOCK)).unwrap();
        lock.lock().unwrap();
        assert!(run(&install, None, |_, _| {}).is_err());
        drop(lock);
        assert!(!run(&install, None, |_, _| {}).unwrap());
        fs::remove_dir_all(&root).unwrap();
    }
}
