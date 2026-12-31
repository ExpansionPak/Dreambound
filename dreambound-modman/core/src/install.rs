use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const GAME_ID: &str = crate::GAME_ID;
pub const GAME_EXE: &str = if cfg!(windows) { "KirbyRecomp.exe" } else { "KirbyRecomp" };
pub const LAUNCHER_EXE: &str = if cfg!(windows) { "Dreambound.exe" } else { "Dreambound" };
pub const DISC_EXTENSIONS: &[&str] = &["iso", "wbfs", "rvz", "wia", "ciso", "gcz"];

const MARKER: &str = "portable.txt";
const MARKER_DEPTH: usize = 4;
const POINTER_FILE: &str = "launcher.toml";
// main.dol on the retail disc, before the metafortress patch
const RETAIL_DOL: &str = "f05f4c99e42ec4bcb32780a724088ced17dfc51c540f4c3a0e03411d7fe3a289";

#[derive(Debug, Clone, PartialEq)]
pub struct Install {
    pub root: PathBuf,
    // the game, when it isn't in root/bin
    program: Option<PathBuf>,
}

impl Install {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into(), program: None }
    }

    /// started by RecompLauncher: the game stays where it was unpacked, everything we write goes in data
    pub fn in_launcher(data: PathBuf) -> Self {
        Self { root: std::path::absolute(&data).unwrap_or(data), program: payload_dir() }
    }

    pub fn bin(&self) -> PathBuf {
        self.program.clone().unwrap_or_else(|| self.root.join("bin"))
    }

    pub fn exe(&self) -> PathBuf {
        let flat = self.root.join(GAME_EXE);
        if flat.is_file() && !self.bin().join(GAME_EXE).is_file() { flat } else { self.bin().join(GAME_EXE) }
    }

    pub fn user_data(&self) -> PathBuf {
        self.root.join("UserData")
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.user_data().join("mods")
    }

    pub fn config_path(&self) -> PathBuf {
        self.user_data().join("Config.toml")
    }

    pub fn default_data_dir(&self) -> PathBuf {
        self.root.join("game").join("DATA")
    }

    pub fn is_installed(&self) -> bool {
        self.root.join(MARKER).is_file() && self.exe().is_file()
    }

    pub fn dvd_root(&self) -> Option<PathBuf> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        let value = doc.get("paths")?.get("dvd_root")?.as_str()?.to_string();
        if value.is_empty() {
            return None;
        }
        let path = PathBuf::from(value);
        Some(if path.is_absolute() { path } else { normalize(&self.user_data().join(path)) })
    }

    pub fn disc_ready(&self) -> bool {
        self.dvd_root().is_some_and(|d| is_data_dir(&d))
    }

    pub fn set_dvd_root(&self, dir: &Path) -> Result<()> {
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        let value = match dir.strip_prefix(&self.root) {
            Ok(rel) => Path::new("..").join(rel),
            Err(_) => dir.clone(),
        };
        let value = value.to_string_lossy().replace('\\', "/");
        self.edit_config(|doc| {
            doc["paths"]["dvd_root"] = toml_edit::value(value);
        })
    }

    pub fn video(&self, key: &str) -> Option<String> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        doc.get("video")?.get(key)?.as_str().map(str::to_string)
    }

    pub fn video_float(&self, key: &str) -> Option<f64> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        let v = doc.get("video")?.get(key)?;
        v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
    }

    pub fn set_video_float(&self, key: &str, value: f64) -> Result<()> {
        self.edit_config(|doc| {
            if !doc.contains_key("video") {
                doc["video"] = toml_edit::table();
            }
            doc["video"][key] = toml_edit::value(value);
        })
    }

    pub fn video_bool(&self, key: &str) -> Option<bool> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        doc.get("video")?.get(key)?.as_bool()
    }

    pub fn set_video_bool(&self, key: &str, value: bool) -> Result<()> {
        self.edit_config(|doc| {
            if !doc.contains_key("video") {
                doc["video"] = toml_edit::table();
            }
            doc["video"][key] = toml_edit::value(value);
        })
    }

    pub fn config_bool(&self, table: &str, key: &str) -> Option<bool> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        doc.get(table)?.get(key)?.as_bool()
    }

    pub fn set_config_bool(&self, table: &str, key: &str, value: bool) -> Result<()> {
        self.edit_config(|doc| {
            if !doc.contains_key(table) {
                doc[table] = toml_edit::table();
            }
            doc[table][key] = toml_edit::value(value);
        })
    }

    pub fn input_bool(&self, key: &str) -> Option<bool> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        doc.get("input")?.get(key)?.as_bool()
    }

    pub fn set_input_bool(&self, key: &str, value: bool) -> Result<()> {
        self.edit_config(|doc| {
            if !doc.contains_key("input") {
                doc["input"] = toml_edit::table();
            }
            doc["input"][key] = toml_edit::value(value);
        })
    }

    pub fn set_video(&self, key: &str, value: &str) -> Result<()> {
        self.edit_config(|doc| {
            if !doc.contains_key("video") {
                doc["video"] = toml_edit::table();
            }
            doc["video"][key] = toml_edit::value(value);
        })
    }

    /// the in-game menu keeps its mappings here and they win over the controller's own file
    pub fn drop_controller_mappings(&self) -> Result<()> {
        if !self.config_path().is_file() {
            return Ok(());
        }
        self.edit_config(|doc| {
            if let Some(t) = doc.get_mut("controller").and_then(|c| c.as_table_like_mut()) {
                let keys: Vec<String> = t.iter().map(|(k, _)| k.to_string()).filter(|k| is_mapping(k)).collect();
                for k in keys {
                    t.remove(&k);
                }
            }
        })
    }

    pub fn launcher_value(&self, key: &str) -> Option<String> {
        let text = fs::read_to_string(self.config_path()).ok()?;
        let doc: toml_edit::DocumentMut = text.parse().ok()?;
        doc.get("launcher")?.get(key)?.as_str().map(str::to_string)
    }

    pub fn set_launcher_value(&self, key: &str, value: &str) -> Result<()> {
        self.edit_config(|doc| {
            if !doc.contains_key("launcher") {
                doc["launcher"] = toml_edit::table();
            }
            doc["launcher"][key] = toml_edit::value(value);
        })
    }

    pub fn edit_config(&self, f: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<()> {
        let path = self.config_path();
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("can't read {}", path.display())),
        };
        let mut doc: toml_edit::DocumentMut = text.parse().with_context(|| format!("bad {}", path.display()))?;
        if !doc.contains_key("paths") {
            doc["paths"] = toml_edit::table();
        }
        f(&mut doc);
        fs::create_dir_all(self.user_data())?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, doc.to_string())?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }
}

fn is_mapping(key: &str) -> bool {
    const BUTTONS: [&str; 12] = ["a", "b", "x", "y", "start", "z", "l", "r", "up", "down", "left", "right"];
    let button = match key.rsplit_once('_') {
        Some((b, "1" | "2" | "3" | "4")) => b,
        _ => key,
    };
    key.starts_with("expr_") || BUTTONS.contains(&button)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

pub fn portable_root(start: &Path) -> Option<PathBuf> {
    let mut dir = start.to_path_buf();
    for _ in 0..=MARKER_DEPTH {
        if dir.join(MARKER).is_file() {
            return Some(dir);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

/// the folder RecompLauncher keeps everything we write in
pub fn launcher_data() -> Option<PathBuf> {
    std::env::var_os("RECOMPLAUNCHER_DATA").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// started by RecompLauncher: it installs our updates, so we don't
pub fn by_launcher() -> bool {
    std::env::var_os("RECOMPLAUNCHER").is_some_and(|v| v == "1") || launcher_data().is_some()
}

pub fn find_install(arg: Option<PathBuf>) -> Option<Install> {
    if let Some(dir) = arg {
        return Some(Install::new(std::path::absolute(&dir).unwrap_or(dir)));
    }
    if let Some(data) = launcher_data() {
        return Some(Install::in_launcher(data));
    }
    if let Some(root) = exe_dir().and_then(|d| portable_root(&d)) {
        let install = Install::new(root);
        if install.is_installed() {
            return Some(install);
        }
    }
    remembered().filter(Install::is_installed)
}

pub fn default_install_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(local).join("Dreambound");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/Dreambound");
    }
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x).join("dreambound"),
        None => home.join(".local/share/dreambound"),
    }
}

fn config_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(roaming) = std::env::var_os("APPDATA")
    {
        return PathBuf::from(roaming).join("Dreambound");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") {
        return home.join("Library/Preferences/Dreambound");
    }
    match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x).join("dreambound"),
        None => home.join(".config/dreambound"),
    }
}

fn remembered() -> Option<Install> {
    let text = fs::read_to_string(config_dir().join(POINTER_FILE)).ok()?;
    let doc: toml_edit::DocumentMut = text.parse().ok()?;
    Some(Install::new(doc.get("install")?.as_str()?))
}

pub fn remember(install: &Install) -> Result<()> {
    // it knows where we are
    if launcher_data().is_some() {
        return Ok(());
    }
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    let mut doc = toml_edit::DocumentMut::new();
    doc["install"] = toml_edit::value(install.root.to_string_lossy().into_owned());
    fs::write(dir.join(POINTER_FILE), doc.to_string())?;
    Ok(())
}

pub fn payload_dir() -> Option<PathBuf> {
    let dir = exe_dir()?;
    [dir.join("bin"), dir].into_iter().find(|d| d.join(GAME_EXE).is_file())
}

pub fn check_install_dir(dir: &Path) -> Result<()> {
    if dir.as_os_str().is_empty() {
        bail!("Pick a folder.");
    }
    if !dir.is_absolute() {
        bail!("Use a full path.");
    }
    if dir.is_file() {
        bail!("That's a file, not a folder.");
    }
    let probe = dir.join(".dreambound-write-test");
    let ok = fs::create_dir_all(dir).and_then(|_| fs::write(&probe, b"")).is_ok();
    let _ = fs::remove_file(&probe);
    if !ok {
        bail!("Can't write to this folder.");
    }
    Ok(())
}

pub fn is_data_dir(dir: &Path) -> bool {
    dir.join("files").is_dir() && dir.join("sys").join("fst.bin").is_file()
}

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 { 0.0 } else { (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.0) as f32 }
    }

    fn set_current(&self, s: &str) {
        if let Ok(mut c) = self.current.lock() {
            c.clear();
            c.push_str(s);
        }
    }

    fn check_cancel(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) { Err(anyhow!(Canceled)) } else { Ok(()) }
    }
}

#[derive(Debug)]
pub struct Canceled;

impl std::fmt::Display for Canceled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Canceled.")
    }
}

impl std::error::Error for Canceled {}

pub fn is_canceled(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Canceled>().is_some()
}

fn tree_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| if e.path().is_dir() { tree_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) })
        .sum()
}

pub fn copy_payload(payload: &Path, install: &Install, progress: &Progress) -> Result<()> {
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(tree_size(payload), Ordering::Relaxed);
    fs::create_dir_all(&install.root)?;
    let target = install.bin();
    let same = |a: &Path, b: &Path| fs::canonicalize(a).ok().zip(fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b);
    if !same(payload, &target) {
        copy_tree(payload, &target, progress)?;
    } else {
        progress.done.store(progress.total.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    if let Ok(me) = std::env::current_exe() {
        let dest = install.root.join(LAUNCHER_EXE);
        if !same(&me, &dest) {
            let _ = fs::remove_file(&dest);
            fs::copy(&me, &dest).with_context(|| format!("can't copy the launcher to {}", dest.display()))?;
        }
    }
    let marker = install.root.join(MARKER);
    if !marker.is_file() {
        fs::write(&marker, "keeps settings, saves and mods in UserData next to this file\n")?;
    }
    fs::create_dir_all(install.mods_dir())?;
    Ok(())
}

fn copy_tree(from: &Path, to: &Path, progress: &Progress) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if from.join(MARKER).is_file() && (name == "UserData" || name == MARKER) {
            continue;
        }
        let target = to.join(&name);
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target, progress)?;
            continue;
        }
        progress.check_cancel()?;
        progress.set_current(&name.to_string_lossy());
        let mut src = fs::File::open(entry.path())?;
        let mut dst = fs::File::create(&target).with_context(|| format!("can't write {}", target.display()))?;
        copy_counted(&mut src, &mut dst, progress)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = entry.metadata()?.permissions().mode();
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

fn copy_counted(src: &mut impl std::io::Read, dst: &mut impl Write, progress: &Progress) -> Result<()> {
    let mut buf = vec![0u8; 1 << 20];
    loop {
        progress.check_cancel()?;
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DiscInfo {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
    pub data_size: u64,
    pub extracted: bool,
}

fn open_disc(path: &Path) -> Result<nod::read::DiscReader> {
    let options = nod::read::DiscOptions { preloader_threads: 4, ..Default::default() };
    nod::read::DiscReader::new(path, &options).map_err(|e| match e.to_string() {
        m if m.contains("Unknown disc format") => anyhow!("This isn't a Wii disc image."),
        m => anyhow!("Couldn't read this file: {m}"),
    })
}

fn check_id(id: &str) -> Result<()> {
    if id != GAME_ID {
        bail!("This disc is {id}. Dreambound needs {GAME_ID}, the US version.");
    }
    Ok(())
}

// the game's code is built in, a patched dol would never run
fn check_dol(dol: &[u8]) -> Result<()> {
    let hash: String = Sha256::digest(dol).iter().map(|b| format!("{b:02x}")).collect();
    if hash != RETAIL_DOL {
        bail!("This disc has been modded or patched. Dreambound needs an original copy of the game.");
    }
    Ok(())
}

pub fn inspect_disc(path: &Path) -> Result<DiscInfo> {
    let disc = open_disc(path)?;
    let header = disc.header();
    if !header.is_wii() {
        bail!("This isn't a Wii disc image.");
    }
    let id = header.game_id_str().to_string();
    check_id(&id)?;
    let title = header.game_title_str().to_string();
    let mut partition = disc
        .open_partition_kind(nod::common::PartitionKind::Data, &Default::default())
        .map_err(|e| anyhow!("Couldn't open the game partition: {e}"))?;
    let meta = partition.meta().map_err(|e| anyhow!("Couldn't read the game partition: {e}"))?;
    check_dol(&meta.raw_dol)?;
    let fst = nod::disc::fst::Fst::new(&meta.raw_fst).map_err(|e| anyhow!("Bad file table: {e}"))?;
    let data_size = fst.iter().filter(|(_, n, _)| n.is_file()).map(|(_, n, _)| n.length() as u64).sum();
    Ok(DiscInfo { path: path.to_path_buf(), id, title, data_size, extracted: false })
}

pub fn inspect_extracted(dir: &Path) -> Result<DiscInfo> {
    let dir = if !is_data_dir(dir) && is_data_dir(&dir.join("DATA")) { dir.join("DATA") } else { dir.to_path_buf() };
    if !is_data_dir(&dir) {
        bail!("This folder doesn't have sys/fst.bin and files/. Pick the DATA folder of an extracted disc.");
    }
    let boot = fs::read(dir.join("sys").join("boot.bin")).map_err(|_| anyhow!("sys/boot.bin is missing."))?;
    if boot.len() < 0x80 {
        bail!("sys/boot.bin is cut short.");
    }
    let id = String::from_utf8_lossy(&boot[..6]).into_owned();
    check_id(&id)?;
    check_dol(&fs::read(dir.join("sys").join("main.dol")).map_err(|_| anyhow!("sys/main.dol is missing."))?)?;
    let title = String::from_utf8_lossy(&boot[0x20..0x60]).trim_end_matches('\0').to_string();
    Ok(DiscInfo { path: dir, id, title, data_size: 0, extracted: true })
}

pub fn extract_disc(image: &Path, out: &Path, progress: &Progress) -> Result<()> {
    let disc = open_disc(image)?;
    let mut partition = disc
        .open_partition_kind(nod::common::PartitionKind::Data, &Default::default())
        .map_err(|e| anyhow!("Couldn't open the game partition: {e}"))?;
    let meta = partition.meta().map_err(|e| anyhow!("Couldn't read the game partition: {e}"))?;
    let fst = nod::disc::fst::Fst::new(&meta.raw_fst).map_err(|e| anyhow!("Bad file table: {e}"))?;
    let total: u64 = fst.iter().filter(|(_, n, _)| n.is_file()).map(|(_, n, _)| n.length() as u64).sum();
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(total, Ordering::Relaxed);

    if out.exists() {
        fs::remove_dir_all(out).with_context(|| format!("can't clear {}", out.display()))?;
    }
    let sys = out.join("sys");
    fs::create_dir_all(&sys)?;
    let write = |path: PathBuf, bytes: &[u8]| fs::write(&path, bytes).with_context(|| format!("can't write {}", path.display()));
    write(sys.join("boot.bin"), meta.raw_boot.as_ref())?;
    write(sys.join("bi2.bin"), meta.raw_bi2.as_ref())?;
    write(sys.join("apploader.img"), meta.raw_apploader.as_ref())?;
    write(sys.join("fst.bin"), meta.raw_fst.as_ref())?;
    write(sys.join("main.dol"), meta.raw_dol.as_ref())?;
    let disc_dir = out.join("disc");
    fs::create_dir_all(&disc_dir)?;
    {
        use zerocopy::IntoBytes;
        write(disc_dir.join("header.bin"), &disc.header().as_bytes()[..0x100])?;
    }
    if let Some(region) = disc.region() {
        write(disc_dir.join("region.bin"), region)?;
    }
    for (name, bytes) in [
        ("ticket.bin", meta.raw_ticket.as_deref()),
        ("tmd.bin", meta.raw_tmd.as_deref()),
        ("cert.bin", meta.raw_cert_chain.as_deref()),
        ("h3.bin", meta.raw_h3_table.as_deref().map(|t| &t[..])),
    ] {
        if let Some(bytes) = bytes {
            write(out.join(name), bytes)?;
        }
    }

    let files = out.join("files");
    fs::create_dir_all(&files)?;
    for (_, node, path) in fst.iter() {
        progress.check_cancel()?;
        let target = files.join(&path);
        if node.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        progress.set_current(&path);
        let mut file = fs::File::create(&target).with_context(|| format!("can't write {}", target.display()))?;
        let mut reader = partition.open_file(node).with_context(|| format!("can't read {path} from the disc"))?;
        loop {
            progress.check_cancel()?;
            let buf = reader.fill_buf().with_context(|| format!("can't read {path} from the disc"))?;
            let n = buf.len();
            if n == 0 {
                break;
            }
            file.write_all(buf)?;
            reader.consume(n);
            progress.done.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
    Ok(())
}

pub fn add_shortcut(install: &Install) -> Result<()> {
    let launcher = install.root.join(LAUNCHER_EXE);
    if cfg!(windows) {
        let programs = std::env::var_os("APPDATA").map(PathBuf::from).ok_or_else(|| anyhow!("no APPDATA"))?;
        let lnk = programs.join("Microsoft/Windows/Start Menu/Programs/Dreambound.lnk");
        let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.Save()",
            quote(&lnk),
            quote(&launcher),
            quote(&install.root)
        );
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .status()?;
        if !status.success() {
            bail!("powershell exited with {status}");
        }
    } else if cfg!(target_os = "linux") {
        let apps = match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            Some(x) => PathBuf::from(x).join("applications"),
            None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/applications"),
        };
        fs::create_dir_all(&apps)?;
        let icon = install.bin().join("icon.png");
        let mut entry = format!(
            "[Desktop Entry]\nType=Application\nName=Dreambound\nComment=Kirby's Return to Dream Land\nExec=\"{}\"\nPath={}\nCategories=Game;\nTerminal=false\n",
            launcher.display(),
            install.root.display()
        );
        if icon.is_file() {
            entry.push_str(&format!("Icon={}\n", icon.display()));
        }
        fs::write(apps.join("dreambound.desktop"), entry)?;
    }
    Ok(())
}

pub fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

#[cfg(test)]
mod dol_tests {
    use super::*;

    #[test]
    fn patched_folder_is_refused() {
        let root = std::env::temp_dir().join(format!("db-dol-{}", std::process::id()));
        fs::create_dir_all(root.join("files")).unwrap();
        fs::create_dir_all(root.join("sys")).unwrap();
        fs::write(root.join("sys/fst.bin"), b"x").unwrap();
        let mut boot = vec![0u8; 0x80];
        boot[..6].copy_from_slice(GAME_ID.as_bytes());
        fs::write(root.join("sys/boot.bin"), boot).unwrap();
        let missing = inspect_extracted(&root).unwrap_err().to_string();
        fs::write(root.join("sys/main.dol"), b"patched").unwrap();
        let patched = inspect_extracted(&root).unwrap_err().to_string();
        fs::remove_dir_all(&root).unwrap();
        assert!(missing.contains("missing"), "{missing}");
        assert!(patched.contains("modded"), "{patched}");
    }

    // DREAMBOUND_TEST_DISC: a retail image or DATA folder, DREAMBOUND_TEST_PATCHED: a modded one
    #[test]
    fn real_discs() {
        let inspect = |p: PathBuf| if p.is_dir() { inspect_extracted(&p) } else { inspect_disc(&p) };
        if let Some(p) = std::env::var_os("DREAMBOUND_TEST_DISC") {
            inspect(p.into()).unwrap();
        }
        if let Some(p) = std::env::var_os("DREAMBOUND_TEST_PATCHED") {
            assert!(inspect(p.into()).unwrap_err().to_string().contains("modded"));
        }
    }
}

#[cfg(test)]
mod mapping_tests {
    use super::*;

    #[test]
    fn only_mappings_go() {
        let root = std::env::temp_dir().join(format!("db-map-{}", std::process::id()));
        let i = Install::new(&root);
        fs::create_dir_all(i.user_data()).unwrap();
        let keep = "[paths]\ndvd_root = \"x\"\n\n[controller]\nrumble = true\nsteam_input_override = true\n";
        fs::write(i.config_path(), format!("{keep}a = \"south\"\nleft_4 = \"west\"\nexpr_1_a = \"x\"\n")).unwrap();
        i.drop_controller_mappings().unwrap();
        let left = fs::read_to_string(i.config_path()).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(left, keep);
    }
}
