// an online match closes the game and starts it again as a new process, this stays with it until the last one closes

use crate::{Paths, launch_child};
use anyhow::Result;
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::sync::Mutex;
use std::thread::JoinHandle;

// the one our window started
static GAME: Mutex<Option<JoinHandle<i32>>> = Mutex::new(None);

/// starts the game, returns the exit code of the last process it became
pub fn play(paths: &Paths) -> Result<i32> {
    os::adopt();
    let game = launch_child(paths)?;
    stay(game, paths.game_exe.as_deref().unwrap_or(Path::new("")))
}

/// like `play` for our window, that stays open meanwhile. closed gets the exit code
pub fn start(paths: &Paths, closed: impl FnOnce(i32) + Send + 'static) -> Result<()> {
    os::adopt();
    let game = launch_child(paths)?;
    let exe = paths.game_exe.clone().unwrap_or_default();
    let stays = std::thread::spawn(move || {
        let code = stay(game, &exe).unwrap_or(1);
        closed(code);
        code
    });
    *GAME.lock().unwrap() = Some(stays);
    Ok(())
}

/// for when our window closed: stays until the game closes too, returns the exit code of the last one
pub fn finish() -> i32 {
    let game = GAME.lock().unwrap().take();
    game.map_or(0, |g| g.join().unwrap_or(1))
}

fn stay(mut game: Child, exe: &Path) -> Result<i32> {
    let mut last = exit_code(game.wait()?);
    // game stays around until here, so its pid can't be someone else's yet
    os::follow(game.id(), exe, |status| last = exit_code(status));
    Ok(last)
}

// a signal gives what a shell says, 128 and its number
fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

#[cfg(target_os = "linux")]
mod os {
    use std::fs;
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::ExitStatus;

    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
        fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    }
    const PR_SET_CHILD_SUBREAPER: i32 = 36;

    /// what the game leaves behind becomes our child, also in a session of its own.
    /// that's how we get its exit code, and how RecompLauncher finds it when it closes the game
    pub fn adopt() {
        unsafe { prctl(PR_SET_CHILD_SUBREAPER, 1u64, 0u64, 0u64, 0u64) };
    }

    pub fn follow(_pid: u32, exe: &Path, mut ended: impl FnMut(ExitStatus)) {
        let exe = exe.canonicalize().unwrap_or_default();
        while let Some(pid) = child(&exe) {
            let mut status = 0;
            while unsafe { waitpid(pid, &mut status, 0) } != pid {
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    return;
                }
            }
            ended(ExitStatus::from_raw(status));
        }
    }

    fn child(exe: &Path) -> Option<i32> {
        let me = std::process::id().to_string();
        // the kernel keeps 15 characters
        let name = exe.file_name()?.as_encoded_bytes();
        let name = &name[..name.len().min(15)];
        fs::read_dir("/proc").ok()?.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).find(|pid: &i32| {
            // pid (name) state parent ...
            let Ok(stat) = fs::read(format!("/proc/{pid}/stat")) else { return false };
            let Some(open) = stat.iter().position(|b| *b == b'(') else { return false };
            let Some(close) = stat.iter().rposition(|b| *b == b')') else { return false };
            let ours = String::from_utf8_lossy(&stat[close + 1..]).split_whitespace().nth(1) == Some(&me);
            // one that crashed right away only has its name left, a running one calls itself "Main thread"
            ours && (stat[open + 1..close] == *name || fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|e| e == exe))
        })
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::ExitStatusExt;
    use std::path::Path;
    use std::process::ExitStatus;

    #[repr(C)]
    struct ProcessEntry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        exe: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32;
        fn GetExitCodeProcess(handle: *mut c_void, code: *mut u32) -> i32;
    }
    const TH32CS_SNAPPROCESS: u32 = 2;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const INFINITE: u32 = u32::MAX;

    // RecompLauncher's job already has everything the game starts
    pub fn adopt() {}

    pub fn follow(mut pid: u32, exe: &Path, mut ended: impl FnMut(ExitStatus)) {
        let name = exe.file_name().unwrap_or_default().to_string_lossy();
        // an open one keeps its pid
        let mut _open;
        while let Some(next) = child(pid, &name) {
            let handle = unsafe { OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, next) };
            if handle.is_null() {
                return;
            }
            let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
            let mut code = 0;
            unsafe { WaitForSingleObject(handle.as_raw_handle(), INFINITE) };
            if unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) } == 0 {
                return;
            }
            ended(ExitStatus::from_raw(code));
            pid = next;
            _open = handle;
        }
    }

    fn child(parent: u32, name: &str) -> Option<u32> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot as isize == -1 {
            return None;
        }
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        let mut entry: ProcessEntry = unsafe { std::mem::zeroed() };
        entry.size = size_of::<ProcessEntry>() as u32;
        let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
        while more != 0 {
            let len = entry.exe.iter().position(|c| *c == 0).unwrap_or(entry.exe.len());
            if entry.parent == parent && String::from_utf16_lossy(&entry.exe[..len]).eq_ignore_ascii_case(name) {
                return Some(entry.pid);
            }
            more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
        }
        None
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod os {
    pub fn adopt() {}
    pub fn follow(_pid: u32, _exe: &std::path::Path, _ended: impl FnMut(std::process::ExitStatus)) {}
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    // starts itself again in its own session and closes, like netplay does
    #[test]
    fn the_last_one_counts() {
        let dir = std::env::temp_dir().join(format!("dreambound-session-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // not the game's name, another test has that one running
        let exe = dir.join("MatchTest");
        fs::copy(fs::canonicalize("/bin/sh").unwrap(), &exe).unwrap();
        os::adopt();
        let run = |then: &str| {
            let script = format!("setsid '{}' -c '{then}' & sleep 0.3; exit 0", exe.display());
            // a process another test starts can still have it open for writing
            let game = loop {
                match Command::new(&exe).args(["-c", &script]).spawn() {
                    Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(std::time::Duration::from_millis(20)),
                    game => break game.unwrap(),
                }
            };
            stay(game, &exe).unwrap()
        };
        assert_eq!(run("sleep 1; exit 7"), 7);
        assert_eq!(run("sleep 1; kill -SEGV $$"), 139);
        assert_eq!(run("sleep 1; exit 0"), 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
