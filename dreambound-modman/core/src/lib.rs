// mods folder model

pub mod install;
pub mod pad;
pub mod prepare;
pub mod remote;
pub mod session;
pub mod signed;
pub mod trusted;
pub mod update;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const GAME_ID: &str = "SUKE01";
pub const MOD_API_HEADER: &str = include_str!("../../../runtime/include/wc_mod_api.h");

const LIST_FILE: &str = "modlist.toml";
const MANIFEST_FILE: &str = "mod.toml";
// the old one while a mod is replaced
const OLD: &str = ".old-";
const GAME_EXES: &[&str] = &["KirbyRecomp", "KirbyRecomp.exe", "WiiCompiled", "WiiCompiled.exe"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Code {
    pub linux: Option<String>,
    pub windows: Option<String>,
    pub macos: Option<String>,
}

impl Code {
    fn for_id(id: &str) -> Self {
        Self {
            linux: Some(format!("code/{id}.so")),
            windows: Some(format!("code/{id}.dll")),
            macos: Some(format!("code/{id}.dylib")),
        }
    }

    pub fn for_this_os(&self) -> Option<&str> {
        if cfg!(windows) {
            self.windows.as_deref()
        } else if cfg!(target_os = "macos") {
            self.macos.as_deref()
        } else {
            self.linux.as_deref()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub name: Option<String>,
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub game: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    pub code: Option<Code>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keep: Vec<String>,
}

/// it has code and nobody said yes to that yet
#[derive(Debug, Clone)]
pub struct CodeMod {
    pub name: String,
    pub from: String,
}

impl CodeMod {
    // be as blunt as possible to prevent people from fucking themselves over
    pub fn warning(&self) -> [String; 4] {
        [
            "THIS CAN GET YOU HACKED".into(),
            format!("{} comes from {}, not from us.", self.name, self.from),
            "It's a code mod, and a code mod is a program. It can steal your passwords, delete your files or take over your PC.".into(),
            "We have NOT checked it. Say no unless you know and trust whoever made it.".into(),
        ]
    }
}

impl std::fmt::Display for CodeMod {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.warning().join("\n"))
    }
}

impl std::error::Error for CodeMod {}

// code for any system counts
fn ask_code(m: &Manifest, root: &Path, mods_dir: &Path, from: &str, code_ok: bool) -> Result<()> {
    if m.code.is_some() && !code_ok && !trusted::approved(mods_dir, &m.id, root) {
        let version = m.version.as_deref().unwrap_or("");
        let name = format!("{} {version}", m.name.as_deref().unwrap_or(&m.id));
        return Err(CodeMod { name: name.trim().into(), from: from.into() }.into());
    }
    Ok(())
}

#[derive(Default, Serialize, Deserialize)]
struct ListFile {
    #[serde(default, rename = "mod")]
    mods: Vec<ListEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ListEntry {
    id: String,
    enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModInfo {
    pub id: String,
    pub enabled: bool,
    pub position: usize,
    pub folder: PathBuf,
    pub listed: bool,
    pub manifest: Option<Manifest>,
    pub has_files: bool,
    pub has_textures: bool,
    pub has_code: bool,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

impl ModInfo {
    pub fn display_name(&self) -> &str {
        self.manifest.as_ref().and_then(|m| m.name.as_deref()).unwrap_or(&self.id)
    }

    pub fn version(&self) -> &str {
        self.manifest.as_ref().and_then(|m| m.version.as_deref()).unwrap_or("")
    }

    // ! problems, ~ warnings
    pub fn mark(&self) -> &'static str {
        if !self.problems.is_empty() {
            "!"
        } else if !self.warnings.is_empty() {
            "~"
        } else {
            ""
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Paths {
    pub mods_dir: PathBuf,
    pub game_dir: Option<PathBuf>,
    pub game_exe: Option<PathBuf>,
}

impl Paths {
    pub fn for_install(install: &install::Install) -> Self {
        let exe = install.exe();
        Self {
            mods_dir: install.mods_dir(),
            game_dir: exe.parent().map(Path::to_path_buf),
            game_exe: exe.is_file().then_some(exe),
        }
    }
}

pub const NAME_MAX: usize = 20;

fn is_name_line(line: &str) -> bool {
    line.split_once('=').is_some_and(|(k, _)| k.trim() == "name")
}

// same rules as the mod's CleanName
pub fn clean_online_name(name: &str) -> String {
    name.chars().filter(|c| (' '..='~').contains(c) && *c != '"').take(NAME_MAX).collect()
}

// None: netplay isn't installed
pub fn online_name(mods_dir: &Path) -> Option<String> {
    let dir = mods_dir.join("netplay");
    if !dir.is_dir() {
        return None;
    }
    let text = fs::read_to_string(dir.join("netplay.txt")).unwrap_or_default();
    let name = text.lines().rfind(|l| is_name_line(l)).and_then(|l| l.split_once('='));
    Some(name.map(|(_, v)| clean_online_name(v.trim().trim_matches('"').trim())).unwrap_or_default())
}

// other lines stay as they are
pub fn set_online_name(mods_dir: &Path, name: &str) -> Result<()> {
    let path = mods_dir.join("netplay").join("netplay.txt");
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let line = format!("name = {}", clean_online_name(name).trim());
    let mut out = Vec::new();
    let mut placed = false;
    for l in text.lines() {
        if !is_name_line(l) {
            out.push(l.to_string());
        } else if !placed {
            out.push(line.clone());
            placed = true;
        }
    }
    if !placed {
        out.push(line);
    }
    let tmp = path.with_extension("txt.new");
    fs::write(&tmp, out.join("\n") + "\n")?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn find_paths(mods_dir: Option<PathBuf>, game_dir: Option<PathBuf>) -> Paths {
    let exe_dir = install::exe_dir();
    let game_dir = game_dir
        .or_else(|| std::env::var_os("WIICOMPILED_GAME_DIR").map(PathBuf::from))
        .or_else(|| std::env::current_dir().ok().and_then(|d| game_dir_in(&d)))
        .or_else(|| exe_dir.as_deref().and_then(game_dir_in))
        .or_else(|| install::find_install(None).and_then(|i| i.exe().parent().map(Path::to_path_buf)));
    let game_exe = game_dir.as_ref().and_then(|d| GAME_EXES.iter().map(|e| d.join(e)).find(|p| p.is_file()));
    let mods_dir = mods_dir
        .or_else(|| std::env::var_os("MODMAN_MODS_DIR").map(PathBuf::from))
        .unwrap_or_else(|| match game_dir.as_deref().and_then(install::portable_root) {
            Some(root) => root.join("UserData").join("mods"),
            None => data_dir().join("mods"),
        });
    let abs = |p: PathBuf| std::path::absolute(&p).unwrap_or(p);
    Paths { mods_dir: abs(mods_dir), game_dir: game_dir.map(abs), game_exe: game_exe.map(abs) }
}

fn game_dir_in(dir: &Path) -> Option<PathBuf> {
    [dir.to_path_buf(), dir.join("bin")].into_iter().find(|d| GAME_EXES.iter().any(|e| d.join(e).is_file()))
}

// returns pid
pub fn launch(paths: &Paths) -> Result<u32> {
    Ok(launch_child(paths)?.id())
}

/// like `launch`, for when you want to know when the game closes
pub fn launch_child(paths: &Paths) -> Result<std::process::Child> {
    let exe = paths.game_exe.as_ref().ok_or_else(|| anyhow!("no game, use --game-dir"))?;
    let dir = exe.parent().unwrap_or(Path::new("."));
    Ok(std::process::Command::new(exe).current_dir(dir).spawn()?)
}

/// any copy of the game, netplay restarts it as a new process
pub fn game_running(paths: &Paths) -> bool {
    paths.game_exe.as_deref().is_some_and(exe_running)
}

#[cfg(windows)]
fn exe_running(exe: &Path) -> bool {
    // windows won't open a running exe for writing
    const SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new().write(true).open(exe).is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

#[cfg(not(windows))]
fn exe_running(exe: &Path) -> bool {
    let Ok(exe) = exe.canonicalize() else { return false };
    let Ok(all) = std::fs::read_dir("/proc") else { return false };
    all.flatten().any(|p| std::fs::read_link(p.path().join("exe")).is_ok_and(|e| e == exe))
}

fn data_dir() -> PathBuf {
    if cfg!(windows)
        && let Some(local) = std::env::var_os("LOCALAPPDATA")
    {
        return PathBuf::from(local).join("WiiCompiled");
    }
    if cfg!(target_os = "macos")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join("Library/Application Support/WiiCompiled");
    }
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(x) => PathBuf::from(x).join("WiiCompiled"),
        None => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share/WiiCompiled"),
    }
}

pub fn read_manifest(folder: &Path) -> Result<Manifest> {
    let path = folder.join(MANIFEST_FILE);
    let text = fs::read_to_string(&path).with_context(|| format!("no {}", path.display()))?;
    let manifest: Manifest = toml::from_str(&text).with_context(|| format!("bad {}", path.display()))?;
    if manifest.id.trim().is_empty() {
        bail!("{} has no id", path.display());
    }
    Ok(manifest)
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub struct Mods {
    pub dir: PathBuf,
    list: Vec<ListEntry>,
    // ids in modlist.toml
    listed: HashSet<String>,
}

impl Mods {
    pub fn open(dir: &Path) -> Result<Self> {
        let path = dir.join(LIST_FILE);
        let mut list = match fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<ListFile>(&text).with_context(|| format!("bad {}", path.display()))?.mods,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e).with_context(|| format!("can't read {}", path.display())),
        };
        let listed = list.iter().map(|e| e.id.clone()).collect();
        // unlisted folders go last, disabled
        for folder in mod_folders(dir) {
            if !list.iter().any(|e| e.id == folder) {
                list.push(ListEntry { id: folder, enabled: false });
            }
        }
        Ok(Self { dir: dir.to_path_buf(), list, listed })
    }

    pub fn save(&self) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        let mods = self.list.iter().filter(|e| self.dir.join(&e.id).is_dir()).cloned().collect();
        let text = toml::to_string(&ListFile { mods })?;
        let tmp = self.dir.join(format!("{LIST_FILE}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, self.dir.join(LIST_FILE))?;
        Ok(())
    }

    pub fn ids(&self) -> Vec<String> {
        self.list.iter().map(|e| e.id.clone()).collect()
    }

    // 0-based
    pub fn position(&self, id: &str) -> Result<usize> {
        self.list.iter().position(|e| e.id == id).ok_or_else(|| anyhow!("no mod {id}"))
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        let i = self.position(id)?;
        self.list[i].enabled = enabled;
        Ok(())
    }

    // 0-based, clamped
    pub fn move_to(&mut self, id: &str, position: usize) -> Result<()> {
        let entry = self.list.remove(self.position(id)?);
        self.list.insert(position.min(self.list.len()), entry);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let i = self.position(id)?;
        let folder = self.dir.join(id);
        if folder.is_dir() {
            fs::remove_dir_all(&folder).with_context(|| format!("can't delete {}", folder.display()))?;
        }
        self.list.remove(i);
        Ok(())
    }

    // dir or zip, mod.toml at top or one level down, CodeMod error = has code and code_ok is off
    pub fn install(&mut self, source: &Path, enable: bool, replace: bool, code_ok: bool) -> Result<String> {
        let dir = self.dir.clone();
        self.install_if(source, enable, replace, |m, root| ask_code(m, root, &dir, "a file", code_ok))
    }

    // allow sees what's in the zip itself, before anything is replaced
    fn install_if(&mut self, source: &Path, enable: bool, replace: bool, allow: impl Fn(&Manifest, &Path) -> Result<()>) -> Result<String> {
        restore(&self.dir);
        let staging = self.dir.join(".installing");
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)?;
        let result = self.install_staged(source, &staging, enable, replace, allow);
        let _ = fs::remove_dir_all(&staging);
        result
    }

    fn install_staged(
        &mut self,
        source: &Path,
        staging: &Path,
        enable: bool,
        replace: bool,
        allow: impl Fn(&Manifest, &Path) -> Result<()>,
    ) -> Result<String> {
        if source.is_dir() {
            copy_dir(source, staging)?;
        } else if source.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            extract_zip(source, staging)?;
        } else {
            bail!("{} is not a folder or .zip", source.display());
        }
        let root = find_manifest_root(staging).ok_or_else(|| anyhow!("no mod.toml in {}", source.display()))?;
        let manifest = read_manifest(&root)?;
        if !valid_id(&manifest.id) {
            bail!("bad id {:?}", manifest.id);
        }
        allow(&manifest, &root)?;
        let target = self.dir.join(&manifest.id);
        let old = self.dir.join(format!("{OLD}{}", manifest.id));
        if target.exists() {
            if !replace {
                bail!("{} already installed", manifest.id);
            }
            // fails as a whole when something in there is open
            fs::rename(&target, &old).with_context(|| format!("can't replace {}", target.display()))?;
        }
        if let Err(e) = fs::rename(&root, &target) {
            let _ = fs::rename(&old, &target);
            return Err(e).with_context(|| format!("can't write {}", target.display()));
        }
        let _ = fs::remove_dir_all(&old);
        self.add(&manifest.id, enable);
        Ok(manifest.id)
    }

    pub fn create(&mut self, id: &str, name: Option<&str>, with_code: bool) -> Result<PathBuf> {
        if !valid_id(id) {
            bail!("bad id {id:?}");
        }
        let folder = self.dir.join(id);
        if folder.exists() {
            bail!("{} exists", folder.display());
        }
        fs::create_dir_all(folder.join("files"))?;
        let manifest = Manifest {
            id: id.to_string(),
            name: Some(name.unwrap_or(id).to_string()),
            version: Some("0.1.0".into()),
            game: Some(GAME_ID.into()),
            code: with_code.then(|| Code::for_id(id)),
            ..Default::default()
        };
        fs::write(folder.join(MANIFEST_FILE), toml::to_string(&manifest)?)?;
        if with_code {
            let code = folder.join("code");
            fs::create_dir_all(&code)?;
            fs::write(code.join("wc_mod_api.h"), MOD_API_HEADER)?;
            fs::write(code.join(format!("{id}.c")), code_template(id))?;
            let build = code.join("build.sh");
            fs::write(&build, format!("#!/bin/sh\ncd \"$(dirname \"$0\")\" && cc -shared -fPIC -O2 -o {id}.so {id}.c\n"))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&build, fs::Permissions::from_mode(0o755))?;
            }
        }
        self.add(id, false);
        Ok(folder)
    }

    // keeps an existing entry, enable only turns it on
    fn add(&mut self, id: &str, enable: bool) {
        match self.list.iter_mut().find(|e| e.id == id) {
            Some(e) => e.enabled |= enable,
            None => self.list.push(ListEntry { id: id.to_string(), enabled: enable }),
        }
    }

    pub fn infos(&self) -> Vec<ModInfo> {
        let mut infos: Vec<ModInfo> = self.list.iter().enumerate().map(|(i, e)| self.load_info(i, e)).collect();
        check(&mut infos);
        infos
    }

    fn load_info(&self, position: usize, entry: &ListEntry) -> ModInfo {
        let folder = self.dir.join(&entry.id);
        let mut problems = Vec::new();
        let manifest = if !folder.is_dir() {
            problems.push("folder missing".into());
            None
        } else {
            read_manifest(&folder).map_err(|e| problems.push(format!("{e:#}"))).ok()
        };
        ModInfo {
            id: entry.id.clone(),
            enabled: entry.enabled,
            position,
            listed: self.listed.contains(&entry.id),
            has_files: folder.join("files").is_dir(),
            has_textures: folder.join("textures").is_dir(),
            has_code: manifest.as_ref().and_then(|m| m.code.as_ref()).and_then(Code::for_this_os).is_some(),
            folder,
            manifest,
            problems,
            warnings: Vec::new(),
        }
    }

    pub fn info(&self, id: &str) -> Result<ModInfo> {
        self.infos().into_iter().find(|m| m.id == id).ok_or_else(|| anyhow!("no mod {id}"))
    }
}

fn check(infos: &mut [ModInfo]) {
    let enabled: BTreeMap<String, usize> =
        infos.iter().filter(|m| m.enabled).map(|m| (m.id.clone(), m.position)).collect();
    // disc path -> mod that replaced it last
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    for info in infos.iter_mut() {
        if !info.listed {
            info.warnings.push("not in modlist".into());
        }
        let Some(m) = info.manifest.as_ref() else { continue };
        if m.id != info.id {
            info.problems.push(format!("id is {}", m.id));
        }
        if let Some(game) = m.game.as_ref().filter(|g| *g != GAME_ID) {
            info.problems.push(format!("game is {game}"));
        }
        if let Some(path) = m.code.as_ref().and_then(Code::for_this_os).filter(|p| !info.folder.join(p).is_file()) {
            info.problems.push(format!("missing {path}"));
        }
        if !info.has_code && has_riivolution_code(&info.folder.join("files")) {
            info.problems.push("riivolution code patches, needs a code mod".into());
        }
        if !info.enabled {
            continue;
        }
        for dep in &m.depends {
            match enabled.get(dep) {
                None => info.problems.push(format!("needs {dep}")),
                Some(&p) if p > info.position => info.warnings.push(format!("loads before {dep}")),
                _ => {}
            }
        }
        for c in m.conflicts.iter().filter(|c| enabled.contains_key(*c)) {
            info.problems.push(format!("conflicts with {c}"));
        }
        let mut files = Vec::new();
        walk(&info.folder.join("files"), "", &mut files);
        // texture key is the file name, any subfolder
        let mut textures = Vec::new();
        walk(&info.folder.join("textures"), "", &mut textures);
        files.extend(textures.iter().filter_map(|t| t.rsplit('/').next()).map(|n| format!("textures/{n}")));
        for f in files {
            if let Some(prev) = owners.insert(f.clone(), info.id.clone()) {
                info.warnings.push(format!("overrides {prev} {f}"));
            }
        }
    }
}

// any riivolution xml with <memory>, game refuses to boot on these
fn has_riivolution_code(files: &Path) -> bool {
    let Ok(entries) = fs::read_dir(files.join("riivolution")) else { return false };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")))
        .any(|e| fs::read_to_string(e.path()).is_ok_and(|t| t.contains("<memory")))
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            walk(&entry.path(), &name, out);
        } else {
            out.push(name);
        }
    }
}

fn mod_folders(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(dir)
        .map(|it| {
            it.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// a mod that was being replaced when we got killed is back after this
fn restore(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_prefix(OLD)) else { continue };
        let target = dir.join(id);
        let _ = if target.exists() { fs::remove_dir_all(entry.path()) } else { fs::rename(entry.path(), target) };
    }
}

fn find_manifest_root(dir: &Path) -> Option<PathBuf> {
    if dir.join(MANIFEST_FILE).is_file() {
        return Some(dir.to_path_buf());
    }
    let mut subdirs = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir());
    let only = subdirs.next()?;
    (subdirs.next().is_none() && only.join(MANIFEST_FILE).is_file()).then_some(only)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn extract_zip(zip_path: &Path, to: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(fs::File::open(zip_path)?)?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let Some(rel) = file.enclosed_name() else { bail!("unsafe path in zip: {}", file.name().unwrap_or_default()) };
        let target = to.join(rel);
        if file.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut file, &mut fs::File::create(&target)?)?;
    }
    Ok(())
}

// gui auto reload
pub type Fingerprint = Vec<(String, Option<SystemTime>)>;

pub fn fingerprint(dir: &Path) -> Fingerprint {
    let stamp = |p: PathBuf| fs::metadata(p).and_then(|m| m.modified()).ok();
    let list = (LIST_FILE.to_string(), stamp(dir.join(LIST_FILE)));
    let folders = mod_folders(dir).into_iter().map(|f| {
        let s = stamp(dir.join(&f).join(MANIFEST_FILE));
        (f, s)
    });
    std::iter::once(list).chain(folders).collect()
}

fn code_template(id: &str) -> String {
    format!(
        r#"#include "wc_mod_api.h"

static const WcModApi* api;

// logs the first hit
static int on_call(WcCpu* cpu, const WcHookCall* call, void* user) {{
    (void)cpu;
    (void)user;
    static int seen;
    if (!seen++) api->log("{id}", "hit");
    return 1;
}}

WC_MOD_EXPORT int wc_mod_init(const WcModApi* a, const WcModInfo* info) {{
    if (a->version < WC_MOD_API_VERSION) return 1;
    api = a;
    api->log(info->id, "hello");
    // VIWaitForRetrace
    api->hook_add(0x8002CF30u, WC_HOOK_POST, on_call, 0, 0);
    return 0;
}}
"#
    )
}

// what the game's own startup check wants and this cpu doesn't have, same list as host_cpu_baseline.cpp
pub fn missing_cpu_features() -> Vec<&'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        // the avx ones also need the os to have avx turned on
        macro_rules! missing {
            ($($name:literal => $feature:tt),* $(,)?) => {
                [$(($name, std::arch::is_x86_feature_detected!($feature))),*].into_iter().filter(|(_, has)| !has).map(|(name, _)| name).collect()
            };
        }
        missing!(
            "SSE3" => "sse3",
            "SSSE3" => "ssse3",
            "CMPXCHG16B" => "cmpxchg16b",
            "SSE4.1" => "sse4.1",
            "SSE4.2" => "sse4.2",
            "POPCNT" => "popcnt",
            "FMA" => "fma",
            "MOVBE" => "movbe",
            "AVX" => "avx",
            "F16C" => "f16c",
            "BMI1" => "bmi1",
            "AVX2" => "avx2",
            "BMI2" => "bmi2",
            "LZCNT" => "lzcnt",
        )
    }
    #[cfg(not(target_arch = "x86_64"))]
    Vec::new()
}

#[cfg(test)]
mod online_name_tests {
    use super::*;

    #[test]
    fn keeps_the_rest_of_the_file() {
        let dir = std::env::temp_dir().join(format!("dreambound-name-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(online_name(&dir), None);
        fs::create_dir_all(dir.join("netplay")).unwrap();
        assert_eq!(online_name(&dir).as_deref(), Some(""));
        let file = dir.join("netplay/netplay.txt");
        fs::write(&file, "# name = old\nmatchmaker = a:1\nname = \"Bob\"\ndelay = 3\n").unwrap();
        assert_eq!(online_name(&dir).as_deref(), Some("Bob"));
        set_online_name(&dir, " K\u{e9}irby = 1 ").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "# name = old\nmatchmaker = a:1\nname = Kirby = 1\ndelay = 3\n");
        assert_eq!(online_name(&dir).as_deref(), Some("Kirby = 1"));
        fs::remove_file(&file).unwrap();
        set_online_name(&dir, &"x".repeat(40)).unwrap();
        assert_eq!(online_name(&dir).unwrap().len(), NAME_MAX);
        fs::remove_dir_all(&dir).unwrap();
    }

    // a second copy counts too, that's what a match is
    #[cfg(target_os = "linux")]
    #[test]
    fn sees_a_restarted_game() {
        let dir = std::env::temp_dir().join(format!("dreambound-running-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("KirbyRecomp");
        fs::copy("/bin/sleep", &exe).unwrap();
        assert!(!exe_running(&exe));
        let start = || std::process::Command::new(&exe).arg("30").spawn().unwrap();
        let (mut first, mut second) = (start(), start());
        first.kill().unwrap();
        first.wait().unwrap();
        assert!(exe_running(&exe));
        second.kill().unwrap();
        second.wait().unwrap();
        assert!(!exe_running(&exe));
        fs::remove_dir_all(&dir).unwrap();
    }
}
