// game + launcher updates from the main repo's releases

use crate::install::{Install, LAUNCHER_EXE, Progress};
use crate::remote::{agent, get, latest_tag, limited, plain_link};
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

pub const RELEASE_REPO: &str = "ExpansionPak/Dreambound";
const NIGHTLY_PREFIX: &str = "nightly-";
const BUILD_FILE: &str = "build.txt";
const STAGING: &str = ".update";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Channel {
    #[default]
    Stable,
    Experimental,
    BleedingEdge,
}

impl Channel {
    pub const ALL: [Channel; 3] = [Channel::Stable, Channel::Experimental, Channel::BleedingEdge];

    pub fn key(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Experimental => "experimental",
            Channel::BleedingEdge => "bleeding_edge",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == key)
    }
}

impl std::fmt::Display for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Channel::Stable => "Stable",
            Channel::Experimental => "Experimental",
            Channel::BleedingEdge => "Bleeding edge",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Available {
    pub channel: Channel,
    pub label: String,
    pub notes: String,
    pub sha: String,
    asset: String,
    size: u64,
}

#[derive(Debug, Clone)]
pub enum Status {
    UpToDate(Available),
    Update(Available),
}

#[derive(Debug)]
struct NotFound;

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not found on the update server")
    }
}

impl std::error::Error for NotFound {}

#[derive(Debug)]
struct Limited;

impl std::fmt::Display for Limited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("too many update checks from your internet, try again in an hour")
    }
}

impl std::error::Error for Limited {}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
}

pub fn asset_name() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("Dreambound-windows-x64.zip")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("Dreambound-linux-x64.zip")
    } else {
        None
    }
}

// first line of bin/build.txt, written by ci
pub fn installed_sha(install: &Install) -> Option<String> {
    let text = fs::read_to_string(install.bin().join(BUILD_FILE)).ok()?;
    let sha = text.lines().next()?.trim();
    (!sha.is_empty()).then(|| sha.to_string())
}

pub fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

pub fn channel(install: &Install) -> Channel {
    install.launcher_value("update_channel").and_then(|v| Channel::from_key(&v)).unwrap_or_default()
}

pub fn set_channel(install: &Install, channel: Channel) -> Result<()> {
    install.set_launcher_value("update_channel", channel.key())
}

fn api<T: for<'de> Deserialize<'de>>(agent: &ureq::Agent, path: &str) -> Result<T> {
    let url = format!("https://api.github.com/repos/{RELEASE_REPO}/{path}");
    let text = get(agent, &url, "application/vnd.github+json").call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => anyhow!(NotFound),
        e if limited(&e) => anyhow!(Limited),
        e => anyhow!("can't reach the update server ({e})"),
    })?
        .body_mut()
        .read_to_string()?;
    serde_json::from_str(&text).context("bad answer from the update server")
}

fn read_asset(agent: &ureq::Agent, asset: &Asset) -> Result<String> {
    Ok(get(agent, &asset.url, "application/octet-stream").call()?.body_mut().read_to_string()?)
}

fn nightly_number(tag: &str) -> Option<u64> {
    tag.strip_prefix(NIGHTLY_PREFIX)?.parse().ok()
}

fn pick(agent: &ureq::Agent, channel: Channel) -> Result<Release> {
    match channel {
        Channel::Stable => api(agent, "releases/latest").map_err(|e| if e.is::<NotFound>() { anyhow!("no stable release yet") } else { e }),
        Channel::Experimental => {
            for page in 1..=5 {
                let releases: Vec<Release> = api(agent, &format!("releases?per_page=100&page={page}"))?;
                let last = releases.len() < 100;
                if let Some(r) = releases.into_iter().find(|r| !r.draft && nightly_number(&r.tag_name).is_none()) {
                    return Ok(r);
                }
                if last {
                    break;
                }
            }
            bail!("no releases yet")
        }
        Channel::BleedingEdge => api::<Vec<Release>>(agent, "releases?per_page=100")?
            .into_iter()
            .filter(|r| !r.draft)
            .filter_map(|r| nightly_number(&r.tag_name).map(|n| (n, r)))
            .max_by_key(|(n, _)| *n)
            .map(|(_, r)| r)
            .ok_or_else(|| anyhow!("no ci builds yet")),
    }
}

// newest stable without the api, only knows the tag
fn plain_stable(agent: &ureq::Agent, zip: &str) -> Result<Release> {
    let tag = latest_tag(agent, RELEASE_REPO)?;
    let asset = |name: &str| Asset { name: name.into(), url: plain_link(RELEASE_REPO, &tag, name), size: 0 };
    Ok(Release {
        name: Some(format!("Dreambound {tag}")),
        body: Some(format!("Release notes: https://github.com/{RELEASE_REPO}/releases/tag/{tag}")),
        draft: false,
        assets: vec![asset(zip), asset(BUILD_FILE)],
        tag_name: tag,
    })
}

pub fn check(install: &Install, channel: Channel) -> Result<Status> {
    let Some(want) = asset_name() else { bail!("updates aren't available for this platform") };
    let agent = agent();
    let release = match pick(&agent, channel) {
        Err(e) if channel == Channel::Stable && e.is::<Limited>() => plain_stable(&agent, want)?,
        r => r?,
    };
    let zip = release.assets.iter().find(|a| a.name == want).ok_or_else(|| anyhow!("{} has no {want}", release.tag_name))?;
    let build = release.assets.iter().find(|a| a.name == BUILD_FILE).map(|a| read_asset(&agent, a)).transpose()?;
    let (sha, subject) = match &build {
        Some(text) => {
            let mut lines = text.lines();
            (lines.next().unwrap_or("").trim().to_string(), lines.next().unwrap_or("").trim().to_string())
        }
        None => (api::<Commit>(&agent, &format!("commits/{}", release.tag_name))?.sha, String::new()),
    };
    if sha.is_empty() {
        bail!("{} doesn't say which commit it is", release.tag_name);
    }
    let (label, notes) = match channel {
        Channel::BleedingEdge => (
            format!("{} ({})", release.tag_name, short(&sha)),
            format!("{} {subject}", short(&sha)).trim().to_string(),
        ),
        _ => (
            release.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| release.tag_name.clone()),
            release.body.clone().unwrap_or_default().trim().to_string(),
        ),
    };
    let available = Available { channel, label, notes, sha: sha.clone(), asset: zip.url.clone(), size: zip.size };
    Ok(match installed_sha(install) {
        Some(have) if have == sha => Status::UpToDate(available),
        _ => Status::Update(available),
    })
}

fn download(available: &Available, to: &Path, progress: &Progress) -> Result<()> {
    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(available.size, Ordering::Relaxed);
    let mut response = get(&agent(), &available.asset, "application/octet-stream").call().context("download failed")?;
    if available.size == 0 {
        progress.total.store(response.body().content_length().unwrap_or(0), Ordering::Relaxed);
    }
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut file = fs::File::create(to)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            bail!(crate::install::Canceled);
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(())
}

// swap in place, a running exe can be renamed but not overwritten on windows
fn replace(target: &Path, bytes: &mut impl Read, mode: Option<u32>) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let fresh = with_suffix(target, "new");
    let mut file = fs::File::create(&fresh).with_context(|| format!("can't write {}", fresh.display()))?;
    std::io::copy(bytes, &mut file)?;
    drop(file);
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(mode & 0o777))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    if target.exists() {
        let old = with_suffix(target, "old");
        let _ = fs::remove_file(&old);
        fs::rename(target, &old).with_context(|| format!("can't move {} aside", target.display()))?;
    }
    fs::rename(&fresh, target)?;
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{suffix}"));
    path.with_file_name(name)
}

// unpacks Dreambound/... over the install, returns the launcher path to restart
pub fn apply(install: &Install, available: &Available, progress: &Progress) -> Result<PathBuf> {
    let staging = install.root.join(STAGING);
    fs::create_dir_all(&staging)?;
    let zip_path = staging.join("update.zip");
    download(available, &zip_path, progress)?;
    let me = std::env::current_exe().ok();
    let launcher = install.root.join(LAUNCHER_EXE);
    let result = (|| -> Result<()> {
        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path)?).context("the download is damaged")?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let Some(path) = entry.enclosed_name() else { continue };
            let rel: PathBuf = path.components().skip(1).collect();
            if entry.is_dir() || rel.as_os_str().is_empty() {
                continue;
            }
            let mode = entry.unix_mode();
            if rel == Path::new(LAUNCHER_EXE) {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                replace(&launcher, &mut bytes.as_slice(), mode)?;
                if let Some(me) = me.as_deref().filter(|m| m.file_name() == launcher.file_name() && !same(m, &launcher)) {
                    replace(me, &mut bytes.as_slice(), mode)?;
                }
                continue;
            }
            replace(&install.root.join(&rel), &mut entry, mode)?;
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&staging);
    result?;
    Ok(me.filter(|m| m.is_file()).unwrap_or(launcher))
}

fn same(a: &Path, b: &Path) -> bool {
    fs::canonicalize(a).ok().zip(fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b)
}

// leftovers from the last swap, the old launcher is gone by now
pub fn clean_up(install: &Install) {
    let _ = fs::remove_dir_all(install.root.join(STAGING));
    sweep(&install.bin());
    let launchers = [Some(install.root.join(LAUNCHER_EXE)), std::env::current_exe().ok()];
    for launcher in launchers.into_iter().flatten() {
        let _ = fs::remove_file(with_suffix(&launcher, "old"));
        let _ = fs::remove_file(with_suffix(&launcher, "new"));
    }
}

fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            sweep(&path);
        } else if path.extension().is_some_and(|e| e == "old" || e == "new") {
            let _ = fs::remove_file(&path);
        }
    }
}
