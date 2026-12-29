// mod repos on github releases

use crate::signed::{self, Seen};
use crate::trusted::{self, Trusted};
use crate::{Mods, ask_code, read_manifest, valid_id};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use ureq::ResponseExt;

pub const STOCK_REPO: &str = "ExpansionPak/Dreambound-mods";
// they are all in one release there
const STOCK_TAG: &str = "mods";
const REPOS_FILE: &str = "repos.toml";
const SOURCE_FILE: &str = ".source.toml";
const DOWNLOADS: &str = ".downloads";
// held while a mod is put in its place
static INSTALLING: Mutex<()> = Mutex::new(());
// how long a start waits for the list of our mods, and after that for the new ones
const LIST_WAIT: Duration = Duration::from_secs(10);
const DOWNLOAD_WAIT: Duration = Duration::from_secs(20);

#[derive(Default, Serialize, Deserialize)]
struct ReposFile {
    #[serde(default)]
    repo: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Source {
    repo: String,
    tag: String,
}

#[derive(Debug, Clone)]
pub struct Remote {
    pub repo: String,
    pub id: Option<String>,
    pub name: String,
    pub version: String,
    pub description: String,
    pub tag: String,
    file: String,
    asset: String,
    sha256: Option<String>,
}

impl Remote {
    pub fn official(&self) -> bool {
        official(&self.repo)
    }
}

fn official(repo: &str) -> bool {
    repo.eq_ignore_ascii_case(STOCK_REPO)
}

// a mod only gets replaced from the page it came from, ours also takes ones without a page
fn owns(repo: &str, source: Option<&str>) -> bool {
    source.map_or(official(repo), |s| s.eq_ignore_ascii_case(repo))
}

#[derive(Debug, Clone)]
pub struct Update {
    pub id: String,
    pub name: String,
    pub from: String,
    pub remote: Remote,
}

#[derive(Debug, Clone, Default)]
pub struct Check {
    pub updates: Vec<Update>,
    pub available: Vec<Remote>,
    pub errors: Vec<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    name: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
}

#[derive(Serialize, Deserialize)]
struct Index {
    #[serde(default, rename = "mod")]
    mods: Vec<IndexEntry>,
    // only read from our signed one
    #[serde(default, skip_serializing)]
    trusted: Vec<Trusted>,
}

#[derive(Serialize, Deserialize)]
struct IndexEntry {
    id: String,
    name: Option<String>,
    version: String,
    description: Option<String>,
    asset: String,
    sha256: Option<String>,
}

pub fn seeded(mods_dir: &Path) -> bool {
    mods_dir.join(REPOS_FILE).is_file()
}

pub fn repos(mods_dir: &Path) -> Vec<String> {
    fs::read_to_string(mods_dir.join(REPOS_FILE))
        .ok()
        .and_then(|t| toml::from_str::<ReposFile>(&t).ok())
        .map(|f| f.repo)
        .unwrap_or_default()
}

fn save_repos(mods_dir: &Path, repo: Vec<String>) -> Result<()> {
    fs::create_dir_all(mods_dir)?;
    let tmp = mods_dir.join(format!("{REPOS_FILE}.tmp"));
    fs::write(&tmp, toml::to_string(&ReposFile { repo })?)?;
    fs::rename(&tmp, mods_dir.join(REPOS_FILE))?;
    Ok(())
}

pub fn seed(mods_dir: &Path) -> Result<()> {
    if seeded(mods_dir) {
        return Ok(());
    }
    save_repos(mods_dir, vec![STOCK_REPO.to_string()])
}

// owner/name or a github url
pub fn parse_repo(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/').trim_end_matches(".git");
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    let s = s.strip_prefix("www.").unwrap_or(s);
    let s = s.strip_prefix("github.com/").unwrap_or(s);
    let mut parts = s.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

pub fn add_repo(mods_dir: &Path, input: &str) -> Result<String> {
    let repo = parse_repo(input).ok_or_else(|| anyhow!("not a github repo: {input}"))?;
    let mut list = repos(mods_dir);
    if list.iter().any(|r| r.eq_ignore_ascii_case(&repo)) {
        bail!("{repo} is already added");
    }
    list.push(repo.clone());
    save_repos(mods_dir, list)?;
    Ok(repo)
}

pub fn remove_repo(mods_dir: &Path, repo: &str) -> Result<()> {
    let list = repos(mods_dir).into_iter().filter(|r| r != repo).collect();
    save_repos(mods_dir, list)
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent("Dreambound")
        .build()
        .into()
}

pub(crate) fn get(agent: &ureq::Agent, url: &str, accept: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    let req = agent.get(url).header("Accept", accept);
    match std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty()) {
        Some(token) => req.header("Authorization", format!("Bearer {token}")),
        None => req,
    }
}

// the github api allows 60 requests an hour per address
pub(crate) fn limited(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::StatusCode(403 | 429))
}

// plain links have no such limit, /latest redirects to the tag
pub(crate) fn latest_tag(agent: &ureq::Agent, repo: &str) -> Result<String> {
    let page = agent.get(format!("https://github.com/{repo}/releases/latest")).call().with_context(|| format!("can't reach {repo}"))?;
    let tag = page.get_uri().path().split_once("/releases/tag/").map(|(_, tag)| tag.to_string());
    tag.filter(|t| !t.is_empty()).ok_or_else(|| anyhow!("{repo} has no release yet"))
}

pub(crate) fn plain_link(repo: &str, tag: &str, file: &str) -> String {
    format!("https://github.com/{repo}/releases/download/{tag}/{file}")
}

// file names off the release page, for repos without an index
fn page_files(page: &str, repo: &str, tag: &str) -> Vec<String> {
    let start = format!("href=\"/{repo}/releases/download/{tag}/").to_ascii_lowercase();
    let lower = page.to_ascii_lowercase();
    let names = lower.match_indices(&start).filter_map(|(at, _)| page[at + start.len()..].split('"').next());
    names.filter(|n| !n.is_empty() && !n.contains('/')).map(str::to_string).collect()
}

fn version_parts(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect()
}

pub fn newer(candidate: &str, current: &str) -> bool {
    let (a, b) = (version_parts(candidate), version_parts(current));
    let len = a.len().max(b.len());
    let pad = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..len).map(|i| pad(&a, i).cmp(&pad(&b, i))).find(|o| o.is_ne()) == Some(std::cmp::Ordering::Greater)
}

// <id>-<version>.zip
fn parse_asset(name: &str) -> Option<(String, String)> {
    let stem = name.strip_suffix(".zip")?;
    let (id, version) = stem.rsplit_once('-')?;
    (valid_id(id) && version.chars().next().is_some_and(|c| c.is_ascii_digit())).then(|| (id.to_string(), version.to_string()))
}

// latest release: index.toml if there is one, else <id>-<version>.zip assets, else one zip for the whole repo
// ours has to be signed, seen = newest signed list so far
pub fn fetch(repo: &str, seen: &mut Seen, mods_dir: Option<&Path>) -> Result<Vec<Remote>> {
    fetch_list(repo, seen, mods_dir, false)
}

// whole: an error when the release doesn't have every zip on the list
fn fetch_list(repo: &str, seen: &mut Seen, mods_dir: Option<&Path>, whole: bool) -> Result<Vec<Remote>> {
    let agent = agent();
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut plain = false;
    let mut release: Release = match get(&agent, &url, "application/vnd.github+json").call() {
        Ok(mut r) => serde_json::from_str(&r.body_mut().read_to_string()?).with_context(|| format!("bad release from {repo}"))?,
        Err(e) if limited(&e) => {
            plain = true;
            let tag = latest_tag(&agent, repo)?;
            let files = if official(repo) {
                ["index.toml", "index.toml.sig", "signers.toml", "signers.toml.sig"].map(String::from).to_vec()
            } else {
                let page = agent.get(format!("https://github.com/{repo}/releases/expanded_assets/{tag}")).call();
                page_files(&page.with_context(|| format!("can't reach {repo}"))?.body_mut().read_to_string()?, repo, &tag)
            };
            let assets = files.into_iter().map(|n| Asset { url: plain_link(repo, &tag, &n), name: n }).collect();
            Release { tag_name: tag, name: None, assets }
        }
        Err(e) => return Err(e).with_context(|| format!("can't reach {repo}")),
    };
    let tag_version = release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name).to_string();
    let tag = release.tag_name.clone();
    let remote = |id: Option<String>, name: String, version: String, description: String, asset: &Asset| Remote {
        repo: repo.to_string(),
        id,
        name,
        version,
        description,
        tag: tag.clone(),
        file: asset.name.clone(),
        asset: asset.url.clone(),
        sha256: None,
    };
    if let Some(index) = release.assets.iter().find(|a| a.name.eq_ignore_ascii_case("index.toml")) {
        let text = get(&agent, &index.url, "application/octet-stream")
            .call()
            .with_context(|| format!("can't read the index of {repo}"))?
            .body_mut()
            .read_to_string()?;
        if official(repo) {
            let part = |name: &str| -> Result<String> {
                let a = release.assets.iter().find(|a| a.name == name).ok_or_else(|| anyhow!("{repo}: {name} is missing, the mod list is NOT signed"))?;
                Ok(get(&agent, &a.url, "application/octet-stream").call()?.body_mut().read_to_string()?)
            };
            let (index_sig, signers, signers_sig) = (part("index.toml.sig")?, part("signers.toml")?, part("signers.toml.sig")?);
            let files = signed::Files { index: &text, index_sig: &index_sig, signers: &signers, signers_sig: &signers_sig };
            *seen = signed::check(signed::ROOT, &files, seen, signed::now()).with_context(|| repo.to_string())?.1;
        }
        let index: Index = toml::from_str(&text).with_context(|| format!("bad index.toml in {repo}"))?;
        if plain {
            let zips = index.mods.iter().filter(|e| !e.asset.contains(['/', '\\', '?', '#']));
            release.assets.extend(zips.map(|e| Asset { name: e.asset.clone(), url: plain_link(repo, &tag, &e.asset) }));
        }
        if let Some(e) = index.mods.iter().find(|e| whole && !release.assets.iter().any(|a| a.name == e.asset)) {
            bail!("{repo}: {} is on the list but not in the release", e.asset);
        }
        if let Some(dir) = mods_dir.filter(|_| official(repo)) {
            trusted::save(dir, &index.trusted)?;
        }
        return Ok(index
            .mods
            .into_iter()
            .filter(|e| valid_id(&e.id))
            .filter_map(|e| {
                let asset = release.assets.iter().find(|a| a.name == e.asset)?;
                let found = remote(Some(e.id.clone()), e.name.unwrap_or(e.id), e.version, e.description.unwrap_or_default(), asset);
                Some(Remote { sha256: e.sha256, ..found })
            })
            .collect());
    }
    if official(repo) {
        bail!("{repo}: no index.toml, the mod list is NOT signed");
    }
    let zips: Vec<&Asset> = release.assets.iter().filter(|a| a.name.to_ascii_lowercase().ends_with(".zip")).collect();
    let named: Vec<Remote> = zips
        .iter()
        .filter_map(|a| parse_asset(&a.name).map(|(id, version)| remote(Some(id.clone()), id, version, String::new(), a)))
        .collect();
    if !named.is_empty() {
        return Ok(named);
    }
    match zips.as_slice() {
        [only] => {
            let name = release.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| repo.to_string());
            Ok(vec![remote(None, name, tag_version, String::new(), only)])
        }
        _ => bail!("{repo}: latest release has no mod zips"),
    }
}

fn source_of(folder: &Path) -> Option<Source> {
    toml::from_str(&fs::read_to_string(folder.join(SOURCE_FILE)).ok()?).ok()
}

pub fn check(mods_dir: &Path) -> Check {
    check_repos(mods_dir, repos(mods_dir))
}

fn check_repos(mods_dir: &Path, repos: Vec<String>) -> Check {
    let mut out = Check::default();
    let installed: Vec<(String, String, String, Option<String>)> = Mods::open(mods_dir)
        .map(|m| m.infos())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| {
            let source = source_of(&i.folder).map(|s| s.repo);
            let name = i.display_name().to_string();
            let version = i.version().to_string();
            i.manifest.is_some().then_some((i.id, name, version, source))
        })
        .collect();
    let mut seen = Seen::load(mods_dir);
    let before = seen.clone();
    for repo in repos {
        let remotes = match fetch(&repo, &mut seen, Some(mods_dir)) {
            Ok(r) => r,
            Err(e) => {
                out.errors.push(format!("{e:#}"));
                continue;
            }
        };
        for remote in remotes {
            let have = match &remote.id {
                Some(id) => installed.iter().find(|m| &m.0 == id),
                None => installed.iter().find(|m| m.3.as_deref() == Some(repo.as_str())),
            };
            match have {
                Some((_, _, _, source)) if !owns(&repo, source.as_deref()) => {}
                Some((id, name, version, _)) => {
                    if newer(&remote.version, version) {
                        out.updates.push(Update { id: id.clone(), name: name.clone(), from: version.clone(), remote });
                    }
                }
                None => out.available.push(remote),
            }
        }
    }
    if seen != before {
        if let Err(e) = seen.save(mods_dir) {
            out.errors.push(format!("{e:#}"));
        }
    }
    out
}

fn download(remote: &Remote, to: &Path) -> Result<()> {
    let mut response = get(&agent(), &remote.asset, "application/octet-stream")
        .call()
        .with_context(|| format!("can't download {}", remote.tag))?;
    let tmp = to.with_extension("part");
    std::io::copy(&mut response.body_mut().as_reader(), &mut fs::File::create(&tmp)?)?;
    if let Err(e) = verify(remote, &tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, to)?;
    Ok(())
}

// index.toml checksum, other pages may have none
fn verify(remote: &Remote, file: &Path) -> Result<()> {
    let Some(want) = &remote.sha256 else {
        if remote.official() {
            bail!("{} was NOT installed: it has no checksum", remote.name);
        }
        return Ok(());
    };
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(file)?, &mut hash)?;
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(want.trim()) {
        bail!("{} was NOT installed: the download doesn't match its checksum", remote.name);
    }
    Ok(())
}

// returns the mod id, CodeMod error = not ours, has code and code_ok is off
pub fn install(mods_dir: &Path, remote: &Remote, code_ok: bool) -> Result<String> {
    let zip = get_zip(mods_dir, remote)?;
    let result = install_zip(mods_dir, remote, &zip, code_ok);
    let _ = fs::remove_file(&zip);
    result
}

fn get_zip(mods_dir: &Path, remote: &Remote) -> Result<PathBuf> {
    let downloads = mods_dir.join(DOWNLOADS);
    fs::create_dir_all(&downloads)?;
    let zip = downloads.join(&remote.file);
    download(remote, &zip)?;
    Ok(zip)
}

fn install_zip(mods_dir: &Path, remote: &Remote, zip: &Path, code_ok: bool) -> Result<String> {
    let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    crate::restore(mods_dir);
    let mut mods = Mods::open(mods_dir)?;
    let old_id = remote.id.clone().or_else(|| {
        mods.ids().into_iter().find(|id| source_of(&mods_dir.join(id)).is_some_and(|s| s.repo == remote.repo))
    });
    let old = old_id.map(|id| mods_dir.join(id)).filter(|f| f.is_dir());
    let fresh = old.is_none();
    let id = mods.install_if(zip, false, true, |m, root| {
        let id = m.id.as_str();
        if remote.id.as_deref().is_some_and(|want| want != id) {
            bail!("{} was NOT installed: it calls itself {id} inside", remote.name);
        }
        let there = mods_dir.join(id);
        let source = source_of(&there).map(|s| s.repo);
        if there.is_dir() && !owns(&remote.repo, source.as_deref()) {
            bail!("{} was NOT installed: it would replace {id}, which isn't from {}", remote.name, remote.repo);
        }
        ask_code(m, root, mods_dir, &remote.repo, code_ok || remote.official())?;
        // before it takes the place of the old one, so that one is never there without them
        for (rel, bytes) in old.as_deref().map(keep_files).unwrap_or_default() {
            let target = root.join(rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, bytes)?;
        }
        fs::write(root.join(SOURCE_FILE), toml::to_string(&Source { repo: remote.repo.clone(), tag: remote.tag.clone() })?)?;
        Ok(())
    })?;
    if !fresh {
        // the player can have turned one on or off while it was unpacking
        mods = Mods::open(mods_dir)?;
    } else if read_manifest(&mods_dir.join(&id)).map(|m| m.default_enabled.unwrap_or(true)).unwrap_or(true) {
        mods.set_enabled(&id, true)?;
    }
    mods.save()?;
    Ok(id)
}

/// before we close: waits for the mod that's being installed, and starts no other one
pub fn last_install() {
    std::mem::forget(INSTALLING.lock());
}

fn keep_files(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let Ok(manifest) = read_manifest(folder) else { return Vec::new() };
    manifest
        .keep
        .iter()
        .filter(|rel| !rel.contains("..") && !Path::new(rel).is_absolute())
        .filter_map(|rel| fs::read(folder.join(rel)).ok().map(|b| (rel.clone(), b)))
        .collect()
}

// first start: add the stock repo, install everything from it
pub fn first_boot(mods_dir: &Path) -> Result<Vec<String>> {
    seed(mods_dir)?;
    let check = check(mods_dir);
    if let Some(e) = check.errors.first() {
        bail!("{e}");
    }
    let mut done = Vec::new();
    for remote in check.available.iter().filter(|r| r.repo == STOCK_REPO) {
        done.push(install(mods_dir, remote, false)?);
    }
    for update in check.updates.iter().filter(|u| u.remote.repo == STOCK_REPO) {
        done.push(install(mods_dir, &update.remote, false)?);
    }
    Ok(done)
}

/// first_boot for the setup without a window: the mods come from a folder that was shipped with us, not from the internet.
/// again after every update, what the player turned off or added stays. does nothing without that folder
pub fn install_shipped(mods_dir: &Path, shipped: &Path) -> Result<()> {
    let text = match fs::read_to_string(shipped.join("index.toml")) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("can't read {}", shipped.display())),
    };
    let index: Index = toml::from_str(&text).with_context(|| format!("bad index.toml in {}", shipped.display()))?;
    crate::restore(mods_dir);
    seed(mods_dir)?;
    for entry in index.mods.into_iter().filter(|e| valid_id(&e.id)) {
        let there = mods_dir.join(&entry.id);
        // the player has another mod with this name, or got a newer one from Get mods
        let theirs = there.is_dir() && !owns(STOCK_REPO, source_of(&there).map(|s| s.repo).as_deref());
        if theirs || read_manifest(&there).is_ok_and(|m| newer(m.version.as_deref().unwrap_or(""), &entry.version)) {
            continue;
        }
        let zip = shipped.join(&entry.asset);
        let remote = Remote {
            repo: STOCK_REPO.into(),
            name: entry.name.unwrap_or_else(|| entry.id.clone()),
            id: Some(entry.id),
            version: entry.version,
            description: entry.description.unwrap_or_default(),
            tag: STOCK_TAG.into(),
            file: entry.asset,
            asset: String::new(),
            sha256: entry.sha256,
        };
        verify(&remote, &zip).with_context(|| zip.display().to_string())?;
        install_zip(mods_dir, &remote, &zip, false)?;
    }
    Ok(())
}

/// for our build: all mods on our signed list, as the folder install_shipped reads
pub fn ship(to: &Path) -> Result<()> {
    ship_mods(to, fetch_list(STOCK_REPO, &mut Seen::default(), None, true)?)
}

fn ship_mods(to: &Path, remotes: Vec<Remote>) -> Result<()> {
    if remotes.is_empty() {
        bail!("there are no mods on the list");
    }
    fs::create_dir_all(to)?;
    let mut index = Index { mods: Vec::new(), trusted: Vec::new() };
    for r in remotes {
        download(&r, &to.join(&r.file)).with_context(|| r.file.clone())?;
        let id = r.id.context("a mod without an id")?;
        index.mods.push(IndexEntry { id, name: Some(r.name), version: r.version, description: Some(r.description), asset: r.file, sha256: r.sha256 });
    }
    Ok(fs::write(to.join("index.toml"), toml::to_string(&index)?)?)
}

enum Step {
    List(Check),
    Mod(Update, Result<PathBuf>),
}

/// before a start from a launcher: newer versions of our own mods that are installed, on or off.
/// it doesn't wait long for the internet, and nothing gets replaced anymore once it's back.
/// say: a line for the log
pub fn update_stock(mods_dir: &Path, say: impl FnMut(String)) {
    crate::restore(mods_dir);
    // they took our page off the list
    if !repos(mods_dir).iter().any(|r| official(r)) {
        return;
    }
    // from a run that didn't wait for them
    let _ = fs::remove_dir_all(mods_dir.join(DOWNLOADS));
    let (send, steps) = channel();
    let dir = mods_dir.to_path_buf();
    // can hang for longer than we want to wait. it only downloads, and stops when nobody listens anymore
    std::thread::spawn(move || {
        let check = check_repos(&dir, vec![STOCK_REPO.into()]);
        let mut updates = check.updates.clone();
        // a match needs the same version on both sides, so that one can't wait
        updates.sort_by_key(|u| u.id != "netplay");
        if send.send(Step::List(check)).is_err() {
            return;
        }
        for update in updates {
            let zip = get_zip(&dir, &update.remote);
            if send.send(Step::Mod(update, zip)).is_err() {
                return;
            }
        }
    });
    install_steps(mods_dir, &steps, LIST_WAIT, DOWNLOAD_WAIT, say);
}

fn install_steps(mods_dir: &Path, steps: &Receiver<Step>, list_wait: Duration, download_wait: Duration, mut say: impl FnMut(String)) {
    let check = match steps.recv_timeout(list_wait) {
        Ok(Step::List(check)) => check,
        _ => return say("Stock mods: no answer in time, starting with the ones that are here".into()),
    };
    if let Some(e) = check.errors.first() {
        return say(format!("Stock mods: couldn't look for updates, starting with the ones that are here: {e}"));
    }
    if check.updates.is_empty() {
        return say("Stock mods: up to date".into());
    }
    let end = Instant::now() + download_wait;
    for _ in &check.updates {
        let Ok(Step::Mod(update, zip)) = steps.recv_timeout(end.saturating_duration_since(Instant::now())) else {
            return say("Stock mods: the download takes too long, starting with the ones that are here".into());
        };
        let done = zip.and_then(|zip| {
            if !mods_dir.join(&update.id).is_dir() {
                bail!("it was removed");
            }
            let done = install_zip(mods_dir, &update.remote, &zip, false);
            let _ = fs::remove_file(&zip);
            done
        });
        say(match done {
            Ok(_) => format!("Stock mods: updated {} from {} to {}", update.id, update.from, update.remote.version),
            Err(e) => format!("Stock mods: {} stays at {}: {e:#}", update.id, update.from),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_off_the_release_page() {
        let page = r#"<a href="/Some/Repo/releases/download/v1/cool-1.0.zip" class="x"> <a href="/some/repo/archive/v1.zip"> <a href="/some/repo/releases/download/v1/index.toml">"#;
        assert_eq!(page_files(page, "some/repo", "v1"), ["cool-1.0.zip", "index.toml"]);
        assert!(page_files(page, "some/repo", "v2").is_empty());
    }

    #[test]
    fn checksum() {
        let file = std::env::temp_dir().join(format!("dreambound-sum-{}", std::process::id()));
        fs::write(&file, b"abc").unwrap();
        let mut r = Remote {
            repo: "expansionpak/dreambound-mods".into(),
            id: None,
            name: "x".into(),
            version: "1".into(),
            description: String::new(),
            tag: "1".into(),
            file: "x.zip".into(),
            asset: String::new(),
            sha256: None,
        };
        assert!(r.official());
        assert!(verify(&r, &file).is_err());
        r.sha256 = Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into());
        assert!(verify(&r, &file).is_ok());
        fs::write(&file, b"abd").unwrap();
        assert!(verify(&r, &file).is_err());
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn only_its_own_page_replaces_a_mod() {
        assert!(owns(STOCK_REPO, None));
        assert!(owns(STOCK_REPO, Some("expansionpak/dreambound-mods")));
        assert!(!owns("someone/mods", Some(STOCK_REPO)));
        assert!(!owns("someone/mods", None));
        assert!(!owns(STOCK_REPO, Some("someone/mods")));

        let dir = std::env::temp_dir().join(format!("dreambound-own-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("mods/netplay")).unwrap();
        let toml = |id: &str| format!("id = \"{id}\"\nname = \"x\"\nversion = \"99\"\n");
        fs::write(dir.join("mods/netplay/mod.toml"), toml("netplay").replace("99", "1")).unwrap();
        fs::write(dir.join("mods/netplay").join(SOURCE_FILE), format!("repo = \"{STOCK_REPO}\"\ntag = \"mods\"\n")).unwrap();
        fs::create_dir_all(dir.join("bad")).unwrap();
        fs::write(dir.join("bad/mod.toml"), toml("netplay")).unwrap();
        let mut r = Remote {
            repo: "someone/mods".into(),
            id: Some("netplay".into()),
            name: "x".into(),
            version: "99".into(),
            description: String::new(),
            tag: "1".into(),
            file: "x.zip".into(),
            asset: String::new(),
            sha256: None,
        };
        let still = || fs::read_to_string(dir.join("mods/netplay/mod.toml")).unwrap().contains("version = \"1\"");
        assert!(install_zip(&dir.join("mods"), &r, &dir.join("bad"), false).is_err() && still());
        // other name on the page than inside
        r.id = Some("cool-textures".into());
        assert!(install_zip(&dir.join("mods"), &r, &dir.join("bad"), false).is_err() && still());
        r.id = None;
        assert!(install_zip(&dir.join("mods"), &r, &dir.join("bad"), false).is_err() && still());
        r.repo = STOCK_REPO.into();
        assert!(install_zip(&dir.join("mods"), &r, &dir.join("bad"), false).is_ok() && !still());
        let _ = fs::remove_dir_all(&dir);
    }

    // what --prepare does after every update
    #[test]
    fn an_update_keeps_what_the_player_did() {
        let dir = std::env::temp_dir().join(format!("dreambound-shipped-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mods, shipped) = (dir.join("mods"), dir.join("stock-mods"));
        fs::create_dir_all(&shipped).unwrap();
        // nothing shipped, and their window still asks
        install_shipped(&mods, &shipped).unwrap();
        assert!(!seeded(&mods));

        let ship = |version: &str| {
            let mut index = String::new();
            for (id, extra) in [("dreamkit", ""), ("netplay", "keep = [\"netplay.txt\"]\n"), ("skip-strap", "")] {
                let asset = format!("{id}-{version}.zip");
                let mut zip = zip::ZipWriter::new(fs::File::create(shipped.join(&asset)).unwrap());
                let toml = format!("id = \"{id}\"\nversion = \"{version}\"\n{extra}[code]\nlinux = \"x.so\"\nwindows = \"x.dll\"\n");
                for (name, text) in [("mod.toml", toml.as_str()), ("x.so", version), ("x.dll", version), ("netplay.txt", "delay = 3\n")] {
                    zip.start_file(format!("{id}/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
                    std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
                }
                zip.finish().unwrap();
                let sha: String = Sha256::digest(fs::read(shipped.join(&asset)).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
                index += &format!("[[mod]]\nid = \"{id}\"\nversion = \"{version}\"\nasset = \"{asset}\"\nsha256 = \"{sha}\"\n");
            }
            fs::write(shipped.join("index.toml"), index).unwrap();
        };
        let read = |file: &str| fs::read_to_string(mods.join(file)).unwrap();
        let on = || -> Vec<(String, bool)> { Mods::open(&mods).unwrap().infos().into_iter().map(|m| (m.id, m.enabled)).collect() };
        let list = |l: &[(&str, bool)]| -> Vec<(String, bool)> { l.iter().map(|(id, on)| (id.to_string(), *on)).collect() };

        // first setup: everything on
        ship("1.0");
        install_shipped(&mods, &shipped).unwrap();
        assert_eq!(on(), list(&[("dreamkit", true), ("netplay", true), ("skip-strap", true)]));

        // the player turns one off, picks a name and adds a mod, first in the order
        fs::create_dir_all(dir.join("cool-hats/files")).unwrap();
        fs::write(dir.join("cool-hats/mod.toml"), "id = \"cool-hats\"\nversion = \"1\"\n").unwrap();
        fs::write(dir.join("cool-hats/files/hat.txt"), "hat").unwrap();
        let mut m = Mods::open(&mods).unwrap();
        m.install(&dir.join("cool-hats"), true, false, false).unwrap();
        m.move_to("cool-hats", 0).unwrap();
        m.set_enabled("skip-strap", false).unwrap();
        m.save().unwrap();
        crate::set_online_name(&mods, "Bob").unwrap();
        let after = list(&[("cool-hats", true), ("dreamkit", true), ("netplay", true), ("skip-strap", false)]);

        ship("1.1");
        install_shipped(&mods, &shipped).unwrap();
        for id in ["dreamkit", "netplay", "skip-strap"] {
            assert_eq!(read(&format!("{id}/x.so")), "1.1");
        }
        assert_eq!(on(), after);
        assert_eq!(read("netplay/netplay.txt"), "delay = 3\nname = Bob\n");
        assert_eq!(read("cool-hats/files/hat.txt"), "hat");

        // a newer one from Get mods stays, so does someone else's with the same name
        fs::write(mods.join("dreamkit/mod.toml"), read("dreamkit/mod.toml").replace("1.1", "2.0")).unwrap();
        fs::write(mods.join("skip-strap").join(SOURCE_FILE), "repo = \"someone/mods\"\ntag = \"1\"\n").unwrap();
        ship("1.2");
        install_shipped(&mods, &shipped).unwrap();
        assert_eq!([read("dreamkit/x.so"), read("netplay/x.so"), read("skip-strap/x.so")], ["1.1", "1.2", "1.1"]);
        assert_eq!(on(), after);

        // damaged: not installed, the old one stays
        ship("1.3");
        fs::write(shipped.join("netplay-1.3.zip"), b"x").unwrap();
        assert!(install_shipped(&mods, &shipped).is_err());
        assert_eq!(read("netplay/x.so"), "1.2");
        let _ = fs::remove_dir_all(&dir);
    }

    // the download still has the old one when Dreambound itself is updated
    #[test]
    fn an_older_shipped_one_never_wins() {
        let dir = std::env::temp_dir().join(format!("dreambound-older-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mods, shipped) = (dir.join("mods"), dir.join("stock-mods"));
        fs::create_dir_all(&shipped).unwrap();
        let make = |version: &str| {
            let asset = format!("netplay-{version}.zip");
            let mut zip = zip::ZipWriter::new(fs::File::create(shipped.join(&asset)).unwrap());
            let toml = format!("id = \"netplay\"\nversion = \"{version}\"\nkeep = [\"netplay.txt\"]\n[code]\nlinux = \"x.so\"\nwindows = \"x.dll\"\n");
            for (name, text) in [("mod.toml", toml.as_str()), ("x.so", version), ("x.dll", version), ("netplay.txt", "")] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
            let sha256: String = Sha256::digest(fs::read(shipped.join(&asset)).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
            let index = format!("[[mod]]\nid = \"netplay\"\nversion = \"{version}\"\nasset = \"{asset}\"\nsha256 = \"{sha256}\"\n");
            let remote = Remote {
                repo: STOCK_REPO.into(),
                id: Some("netplay".into()),
                name: "Netplay".into(),
                version: version.into(),
                description: String::new(),
                tag: STOCK_TAG.into(),
                file: asset.clone(),
                asset: String::new(),
                sha256: Some(sha256),
            };
            (index, remote, shipped.join(asset))
        };
        let ship = |version: &str| {
            fs::write(shipped.join("index.toml"), make(version).0).unwrap();
            install_shipped(&mods, &shipped).unwrap();
        };
        let have = || fs::read_to_string(mods.join("netplay/x.so")).unwrap();

        ship("0.3.2");
        crate::set_online_name(&mods, "Bob").unwrap();
        // what a start does when there's a newer one. 0.3.10 is newer than 0.3.9 too
        let (_, remote, zip) = make("0.3.10");
        install_zip(&mods, &remote, &zip, false).unwrap();
        for older in ["0.3.2", "0.3.9"] {
            ship(older);
            assert_eq!(have(), "0.3.10");
        }
        // killed while it was replaced: the newer one counts, not that its place is empty
        fs::rename(mods.join("netplay"), mods.join(".old-netplay")).unwrap();
        ship("0.3.2");
        assert_eq!(have(), "0.3.10");
        assert_eq!(crate::online_name(&mods).as_deref(), Some("Bob"));
        ship("0.4.0");
        assert_eq!(have(), "0.4.0");
        assert_eq!(crate::online_name(&mods).as_deref(), Some("Bob"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn never_half_replaced() {
        let dir = std::env::temp_dir().join(format!("dreambound-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mods, new) = (dir.join("mods"), dir.join("new"));
        let make = |at: &Path, version: &str, name: &str| {
            fs::create_dir_all(at).unwrap();
            fs::write(at.join("mod.toml"), format!("id = \"netplay\"\nversion = \"{version}\"\nkeep = [\"netplay.txt\"]\n")).unwrap();
            fs::write(at.join("netplay.txt"), name).unwrap();
        };
        let r = Remote {
            repo: STOCK_REPO.into(),
            id: Some("netplay".into()),
            name: "x".into(),
            version: "2".into(),
            description: String::new(),
            tag: "1".into(),
            file: "x.zip".into(),
            asset: String::new(),
            sha256: None,
        };
        let read = |file: &str| fs::read_to_string(mods.join("netplay").join(file)).unwrap();
        // killed halfway: only the old one is there, under its other name
        make(&mods.join(".old-netplay"), "1", "name = Bob\n");
        make(&new, "2", "");
        assert!(install_zip(&mods, &r, &new, false).is_ok());
        assert!(read("mod.toml").contains("\"2\""));
        assert_eq!(read("netplay.txt"), "name = Bob\n");
        assert!(!mods.join(".old-netplay").exists());
        // killed later: the new one is complete
        make(&mods.join(".old-netplay"), "1", "name = Old\n");
        crate::restore(&mods);
        assert!(read("mod.toml").contains("\"2\"") && !mods.join(".old-netplay").exists());
        // windows keeps open files where they are
        #[cfg(windows)]
        {
            make(&new, "3", "");
            let open = std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 0).open(mods.join("netplay/mod.toml")).unwrap();
            assert!(install_zip(&mods, &r, &new, false).is_err());
            drop(open);
            assert!(read("mod.toml").contains("\"2\""));
            assert_eq!(read("netplay.txt"), "name = Bob\n");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    // what --play does before the game starts, without the internet
    #[test]
    fn a_start_only_waits_so_long() {
        let dir = std::env::temp_dir().join(format!("dreambound-start-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mods = dir.join("mods");
        let toml = |id: &str, version: &str| format!("id = \"{id}\"\nversion = \"{version}\"\nkeep = [\"netplay.txt\"]\n[code]\nlinux = \"x.so\"\n");
        for id in ["netplay", "skip-strap"] {
            fs::create_dir_all(mods.join(id)).unwrap();
            fs::write(mods.join(id).join("mod.toml"), toml(id, "1")).unwrap();
            fs::write(mods.join(id).join("netplay.txt"), "name = Bob\n").unwrap();
        }
        let mut list = Mods::open(&mods).unwrap();
        list.set_enabled("netplay", true).unwrap();
        list.save().unwrap();

        // a page that sends this and closes, or never sends the rest
        let page = |body: Vec<u8>, size: usize| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/x.zip", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut to, _) = listener.accept().unwrap();
                let _ = std::io::Read::read(&mut to, &mut [0; 4096]);
                let _ = std::io::Write::write_all(&mut to, format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n").as_bytes());
                let _ = std::io::Write::write_all(&mut to, &body);
            });
            url
        };
        let zip = |id: &str| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (name, text) in [("mod.toml", toml(id, "2")), ("x.so", "2".into()), ("netplay.txt", String::new())] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let update = |id: &str, body: Vec<u8>, size: usize, sum: &[u8]| Update {
            id: id.into(),
            name: id.into(),
            from: "1".into(),
            remote: Remote {
                repo: STOCK_REPO.into(),
                id: Some(id.into()),
                name: id.into(),
                version: "2".into(),
                description: String::new(),
                tag: STOCK_TAG.into(),
                file: format!("{id}-2.zip"),
                asset: page(body, size),
                sha256: Some(Sha256::digest(sum).iter().map(|b| format!("{b:02x}")).collect()),
            },
        };
        let short = Duration::from_millis(300);
        let run = |updates: Vec<Update>, errors: Vec<String>, silent: bool| {
            let (send, steps) = channel();
            if !(silent && updates.is_empty()) {
                send.send(Step::List(Check { updates: updates.clone(), errors, ..Default::default() })).unwrap();
            }
            for u in updates.into_iter().filter(|_| !silent) {
                let zip = get_zip(&mods, &u.remote);
                send.send(Step::Mod(u, zip)).unwrap();
            }
            let (mut said, start) = (Vec::new(), Instant::now());
            install_steps(&mods, &steps, short, short, |l| said.push(l));
            assert!(start.elapsed() < Duration::from_secs(5));
            said.join("\n")
        };
        let state = || {
            let read = |f: &str| fs::read_to_string(mods.join(f)).unwrap();
            let versions = ["netplay", "skip-strap"].map(|id| read_manifest(&mods.join(id)).unwrap().version.unwrap());
            let on: Vec<bool> = Mods::open(&mods).unwrap().infos().iter().map(|m| m.enabled).collect();
            (versions.join(" "), on, read("netplay/netplay.txt"))
        };
        let old = ("1 1".to_string(), vec![true, false], "name = Bob\n".to_string());

        assert!(run(vec![], vec![], true).contains("no answer in time"));
        assert!(run(vec![], vec!["can't reach it".into()], false).contains("can't reach it"));
        assert!(run(vec![], vec![], false).contains("up to date"));
        let good = zip("netplay");
        assert!(run(vec![update("netplay", vec![], 1, b"")], vec![], true).contains("takes too long"));
        // cut off, and not what the list says
        assert!(run(vec![update("netplay", good[..100].to_vec(), good.len(), &good)], vec![], false).contains("stays at 1"));
        assert!(run(vec![update("netplay", good.clone(), good.len(), b"other")], vec![], false).contains("checksum"));
        assert_eq!(state(), old);
        // one broken one doesn't stop the next, and off stays off
        let strap = zip("skip-strap");
        let said = run(vec![update("netplay", b"x".to_vec(), 1, &good), update("skip-strap", strap.clone(), strap.len(), &strap)], vec![], false);
        assert!(said.contains("netplay stays at 1") && said.contains("updated skip-strap from 1 to 2"), "{said}");
        assert!(run(vec![update("netplay", good.clone(), good.len(), &good)], vec![], false).contains("updated netplay"));
        assert_eq!(state(), ("2 2".to_string(), old.1, old.2));
        let _ = fs::remove_dir_all(&dir);
    }

    // what our build puts in the downloads
    #[test]
    fn what_we_ship_installs() {
        let dir = std::env::temp_dir().join(format!("dreambound-ship-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mods, shipped) = (dir.join("mods"), dir.join("stock-mods"));
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in [("mod.toml", "id = \"netplay\"\nversion = \"2\"\n[code]\nlinux = \"x.so\"\n"), ("x.so", "2")] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
        }
        let zip = zip.finish().unwrap().into_inner();
        let remote = |sum: Option<&[u8]>| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let asset = format!("http://{}/x.zip", listener.local_addr().unwrap());
            let body = zip.clone();
            std::thread::spawn(move || {
                let (mut to, _) = listener.accept().unwrap();
                let _ = std::io::Read::read(&mut to, &mut [0; 4096]);
                let _ = std::io::Write::write_all(&mut to, format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
                let _ = std::io::Write::write_all(&mut to, &body);
            });
            Remote {
                repo: STOCK_REPO.into(),
                id: Some("netplay".into()),
                name: "Netplay".into(),
                version: "2".into(),
                description: "Play \"online\"!".into(),
                tag: STOCK_TAG.into(),
                file: "netplay-2.zip".into(),
                asset,
                sha256: sum.map(|s| Sha256::digest(s).iter().map(|b| format!("{b:02x}")).collect()),
            }
        };
        // never half: no list without its mods
        for (bad, why) in [(vec![], "no mods"), (vec![remote(None)], "no checksum"), (vec![remote(Some(b"other"))], "match its checksum")] {
            let e = format!("{:#}", ship_mods(&shipped, bad).unwrap_err());
            assert!(e.contains(why), "{e}");
            assert!(!shipped.join("index.toml").exists() && !shipped.join("netplay-2.zip").exists());
        }
        ship_mods(&shipped, vec![remote(Some(&zip))]).unwrap();
        install_shipped(&mods, &shipped).unwrap();
        assert_eq!(fs::read_to_string(mods.join("netplay/x.so")).unwrap(), "2");
        assert!(Mods::open(&mods).unwrap().infos()[0].enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_code_asks() {
        let dir = std::env::temp_dir().join(format!("dreambound-code-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mods = dir.join("mods");
        let make = |id: &str, code: &str| {
            fs::create_dir_all(dir.join(id)).unwrap();
            fs::write(dir.join(id).join("mod.toml"), format!("id = \"{id}\"\nversion = \"1\"\n{code}")).unwrap();
            dir.join(id)
        };
        let asked = |r: Result<String>| r.unwrap_err().downcast_ref::<crate::CodeMod>().is_some();
        let plain = make("cool-textures", "");
        // code for one system only
        let code = make("cool-code", "[code]\nwindows = \"x.dll\"\n");
        let file = |p: &Path, ok: bool| Mods::open(&mods).unwrap().install(p, true, false, ok);
        assert!(file(&plain, false).is_ok());
        assert!(asked(file(&code, false)) && !mods.join("cool-code").exists());
        assert!(file(&code, true).is_ok());
        let _ = fs::remove_dir_all(&mods);
        let mut r = Remote {
            repo: "someone/mods".into(),
            id: None,
            name: "x".into(),
            version: "1".into(),
            description: String::new(),
            tag: "1".into(),
            file: "x.zip".into(),
            asset: String::new(),
            sha256: None,
        };
        assert!(install_zip(&mods, &r, &plain, false).is_ok());
        assert!(asked(install_zip(&mods, &r, &code, false)));
        assert!(install_zip(&mods, &r, &code, true).is_ok());
        // an update asks again, the old one stays
        assert!(asked(install_zip(&mods, &r, &code, false)) && mods.join("cool-code/mod.toml").is_file());
        let _ = fs::remove_dir_all(&mods);
        r.repo = STOCK_REPO.into();
        assert!(install_zip(&mods, &r, &code, false).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn approved_ones_dont_ask() {
        let dir = std::env::temp_dir().join(format!("dreambound-approved-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (mods, code) = (dir.join("mods"), dir.join("cool-code"));
        fs::create_dir_all(&mods).unwrap();
        fs::create_dir_all(code.join("files/a")).unwrap();
        let toml = "id = \"cool-code\"\nversion = \"1\"\nkeep = [\"mine.txt\"]\n[code]\nlinux = \"x.so\"\n";
        for (f, t) in [("mod.toml", toml), ("x.so", "x"), ("mine.txt", "mine"), ("files/a/B.txt", "hi"), ("files/a.txt", "yo")] {
            fs::write(code.join(f), t).unwrap();
        }
        // made by trusted.py
        let sha = "b2f08d49c0956c14ca432719e1f8a39b4e06a2428b8e5144c23d48c43bc44336";
        let one = |id: &str, sha: &str| Trusted { id: id.into(), version: "1".into(), sha256: sha.into() };
        let install = || Mods::open(&mods).unwrap().install(&code, true, true, false).is_ok();
        assert!(!install());
        trusted::save(&mods, &[one("other", sha), one("cool-code", &"0".repeat(64))]).unwrap();
        assert!(!install());
        trusted::save(&mods, &[one("cool-code", sha)]).unwrap();
        assert!(install());
        // player's own file doesn't count, one byte of code does
        fs::write(code.join("mine.txt"), "other").unwrap();
        assert!(install());
        fs::write(code.join("x.so"), "y").unwrap();
        assert!(!install());
        fs::write(code.join("x.so"), "x").unwrap();
        // taken off again
        trusted::save(&mods, &[]).unwrap();
        assert!(!install());
        let _ = fs::remove_dir_all(&dir);
    }
}
