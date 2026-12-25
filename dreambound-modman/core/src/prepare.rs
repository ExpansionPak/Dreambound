// the wizard's disc step without a window, for launchers

use crate::install::{Install, Progress, extract_disc, inspect_disc, is_data_dir};
use crate::remote;
use anyhow::{Context, Result, anyhow, bail};
use std::fs::{self, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

// written last, says which image the files are from and how they were unpacked
const STAMP: &str = "copy.txt";
// raise it when unpacking changes, everyone's disc is unpacked again then
const UNPACK_VERSION: u32 = 1;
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
    Some(format!("version {UNPACK_VERSION}\n{} {time}\n", meta.len()))
}

// without an image the files we have are fine, when they were unpacked the way we do it now
fn is_current(out: &Path, image: Option<&Path>) -> bool {
    let Ok(have) = fs::read_to_string(out.join(STAMP)) else { return false };
    let version = have.lines().next().and_then(|l| l.strip_prefix("version "));
    is_data_dir(out) && version == Some(&UNPACK_VERSION.to_string()) && image.and_then(stamp).is_none_or(|s| s == have)
}

// the image to unpack, or why there is none. nothing has been touched yet
fn find_image<'a>(out: &Path, image: Option<&'a Path>) -> Result<&'a Path> {
    let why = if is_data_dir(out) {
        "The disc has to be unpacked again for this version of Dreambound"
    } else {
        "The unpacked game is missing"
    };
    let Some(image) = image else { bail!("{why}. Pick your disc image again.") };
    match fs::metadata(image) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            bail!("{why}, but the disc image is no longer at {}. Put it back or pick it again.", image.display())
        }
        _ => Ok(image),
    }
}

// some drives have no file locks, that's no reason to stop
fn held(lock: Result<(), TryLockError>) -> bool {
    matches!(lock, Err(TryLockError::WouldBlock))
}

// inspect_disc only has a text for us. what the system said about reading the image, None when it's about the disc
fn read_error(image: &Path) -> Option<String> {
    let read = || {
        let disc = nod::read::DiscReader::new(image, &Default::default())?;
        disc.open_partition_kind(nod::common::PartitionKind::Data, &Default::default())?.meta()
    };
    match read() {
        // the first ones are nod's own, for what's in the file
        Err(nod::Error::Io(_, e)) => match e.kind() {
            ErrorKind::InvalidData | ErrorKind::InvalidInput | ErrorKind::UnexpectedEof | ErrorKind::Unsupported | ErrorKind::Other => None,
            _ => {
                // nod puts where it was in front of it
                let mut why: &dyn std::error::Error = &e;
                while let Some(source) = why.source() {
                    why = source;
                }
                Some(why.to_string())
            }
        },
        _ => None,
    }
}

/// unpacks the image, or does nothing when that's already done, and installs the mods in stock_mods. true: it unpacked
pub fn run(install: &Install, image: Option<&Path>, stock_mods: &Path, say: impl Fn(f32, &str)) -> Result<bool> {
    let out = install.default_data_dir();
    let dir = out.parent().map(Path::to_path_buf).unwrap_or_default();
    fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
    // the os drops it when we get killed
    let lock = fs::File::create(dir.join(LOCK)).with_context(|| format!("can't write to {}", dir.display()))?;
    if held(lock.try_lock()) {
        bail!("Dreambound is already being set up.");
    }
    let staging = dir.join(STAGING);
    clear(&staging)?;
    fs::create_dir_all(install.mods_dir()).with_context(|| format!("can't create {}", install.mods_dir().display()))?;
    let unpacks = !is_current(&out, image);
    if unpacks {
        unpack_new(find_image(&out, image)?, &staging, &out, &say)?;
    }
    if unpacks || !install.disc_ready() {
        install.set_dvd_root(&out)?;
    }
    // the game works without them, so that's no failed setup, same as in the wizard
    if let Err(e) = remote::install_shipped(&install.mods_dir(), stock_mods) {
        say(0.99, &format!("Couldn't install the stock mods: {e:#}"));
    }
    Ok(unpacks)
}

// the old files stay until the new ones are complete
fn unpack_new(image: &Path, staging: &PathBuf, out: &PathBuf, say: &impl Fn(f32, &str)) -> Result<()> {
    say(0.0, "Reading your disc");
    if let Err(e) = inspect_disc(image) {
        return Err(match read_error(image) {
            Some(why) => anyhow!("Couldn't read {}: {why}", image.display()),
            None => WrongDisc(e.to_string()).into(),
        });
    }
    fs::create_dir_all(staging).with_context(|| format!("can't write to {}", staging.display()))?;
    let done = unpack(image, staging, say).and_then(|()| {
        if let Some(s) = stamp(image) {
            fs::write(staging.join(STAMP), s)?;
        }
        clear(out)?;
        fs::rename(staging, out).with_context(|| format!("can't write {}", out.display()))
    });
    if done.is_err() {
        let _ = clear(staging);
    }
    done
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

    // without mods in the download
    fn run(install: &Install, image: Option<&Path>, say: impl Fn(f32, &str)) -> Result<bool> {
        // a process another test starts can hold on to our lock until it's running
        for _ in 0..20 {
            match super::run(install, image, &install.root.join("stock-mods"), &say) {
                Err(e) if e.to_string().contains("already being set up") => std::thread::sleep(Duration::from_millis(20)),
                done => return done,
            }
        }
        super::run(install, image, &install.root.join("stock-mods"), &say)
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
        fs::write(install.default_data_dir().join(STAMP), format!("version {UNPACK_VERSION}\n1 1\n")).unwrap();
        let image = root.join("other.iso");
        fs::write(&image, b"not a disc").unwrap();
        assert!(run(&install, Some(&image), |_, _| {}).unwrap_err().is::<WrongDisc>());
        assert!(is_data_dir(&install.default_data_dir()));
        fs::remove_dir_all(&root).unwrap();
    }

    // from before there was a version, and from an older one
    #[test]
    fn unpacked_another_way() {
        let root = folder("version");
        let install = Install::new(&root);
        let image = root.join("disc.iso");
        fs::write(&image, b"disc").unwrap();
        let now = stamp(&image).unwrap();
        let out = install.default_data_dir();
        for old in [now.lines().nth(1).unwrap().to_string() + "\n", now.replace(&format!("version {UNPACK_VERSION}"), "version 0")] {
            unpacked(&install, Some(&old));
            fs::write(out.join("files/old.txt"), b"old").unwrap();
            fs::write(&image, b"disc").unwrap();
            // it wants to unpack, this one just isn't a disc
            assert!(run(&install, Some(&image), |_, _| {}).unwrap_err().is::<WrongDisc>());
            fs::remove_file(&image).unwrap();
            let gone = run(&install, Some(&image), |_, _| {}).unwrap_err();
            assert!(!gone.is::<WrongDisc>() && gone.to_string().contains("no longer at"), "{gone}");
            assert!(run(&install, None, |_, _| {}).unwrap_err().to_string().contains("unpacked again"));
            assert_eq!(fs::read_to_string(out.join(STAMP)).unwrap(), old);
            assert!(out.join("files/old.txt").is_file());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    // only another setup counts, not a drive without locks
    #[test]
    fn no_locks_on_this_drive() {
        assert!(held(Err(TryLockError::WouldBlock)));
        assert!(!held(Err(TryLockError::Error(ErrorKind::Unsupported.into()))));
        assert!(!held(Ok(())));
    }

    #[test]
    fn unreadable_isnt_wrong() {
        let root = folder("read");
        let install = Install::new(&root);
        let image = root.join("disc.iso");
        fs::write(&image, [0; 0x100]).unwrap();
        #[cfg(windows)]
        let locked = std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 0).open(&image).unwrap();
        #[cfg(unix)]
        let locked = fs::set_permissions(&image, std::os::unix::fs::PermissionsExt::from_mode(0)).unwrap();
        // root reads everything
        if fs::File::open(&image).is_err() {
            let e = run(&install, Some(&image), |_, _| {}).unwrap_err();
            assert!(!e.is::<WrongDisc>(), "{e}");
        }
        #[allow(clippy::drop_non_drop, dropping_copy_types)]
        drop(locked);
        fs::remove_file(&image).unwrap();
        for bytes in [&b""[..], b"short", &[0; 0x50000]] {
            fs::write(&image, bytes).unwrap();
            let e = run(&install, Some(&image), |_, _| {}).unwrap_err();
            assert!(e.is::<WrongDisc>(), "{e}");
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn one_at_a_time() {
        let root = folder("lock");
        let install = Install::new(&root);
        unpacked(&install, Some(&format!("version {UNPACK_VERSION}\n1 1\n")));
        let lock = fs::File::create(root.join("game").join(LOCK)).unwrap();
        lock.lock().unwrap();
        assert!(run(&install, None, |_, _| {}).is_err());
        drop(lock);
        assert!(!run(&install, None, |_, _| {}).unwrap());
        fs::remove_dir_all(&root).unwrap();
    }
}
