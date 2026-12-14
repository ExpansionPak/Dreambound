// mod repos on github releases

use crate::{Mods, read_manifest, valid_id};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::Duration;

pub const STOCK_REPO: &str = "ExpansionPak/Dreambound-mods";
const REPOS_FILE: &str = "repos.toml";
const SOURCE_FILE: &str = ".source.toml";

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

#[derive(Deserialize)]
struct Index {
    #[serde(default, rename = "mod")]
    mods: Vec<IndexEntry>,
}

#[derive(Deserialize)]
struct IndexEntry {
    id: String,
    name: Option<String>,
    version: String,
    description: Option<String>,
    asset: String,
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
pub fn fetch(repo: &str) -> Result<Vec<Remote>> {
    let agent = agent();
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let text = get(&agent, &url, "application/vnd.github+json")
        .call()
        .with_context(|| format!("can't reach {repo}"))?
        .body_mut()
        .read_to_string()?;
    let release: Release = serde_json::from_str(&text).with_context(|| format!("bad release from {repo}"))?;
    let tag_version = release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name).to_string();
    let remote = |id: Option<String>, name: String, version: String, description: String, asset: &Asset| Remote {
        repo: repo.to_string(),
        id,
        name,
        version,
        description,
        tag: release.tag_name.clone(),
        file: asset.name.clone(),
        asset: asset.url.clone(),
    };
    if let Some(index) = release.assets.iter().find(|a| a.name.eq_ignore_ascii_case("index.toml")) {
        let text = get(&agent, &index.url, "application/octet-stream")
            .call()
            .with_context(|| format!("can't read the index of {repo}"))?
            .body_mut()
            .read_to_string()?;
        let index: Index = toml::from_str(&text).with_context(|| format!("bad index.toml in {repo}"))?;
        return Ok(index
            .mods
            .into_iter()
            .filter(|e| valid_id(&e.id))
            .filter_map(|e| {
                let asset = release.assets.iter().find(|a| a.name == e.asset)?;
                Some(remote(Some(e.id.clone()), e.name.unwrap_or(e.id), e.version, e.description.unwrap_or_default(), asset))
            })
            .collect());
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
    for repo in repos(mods_dir) {
        let remotes = match fetch(&repo) {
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
                Some((id, name, version, _)) => {
                    if newer(&remote.version, version) {
                        out.updates.push(Update { id: id.clone(), name: name.clone(), from: version.clone(), remote });
                    }
                }
                None => out.available.push(remote),
            }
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
    fs::rename(&tmp, to)?;
    Ok(())
}

// returns the mod id
pub fn install(mods_dir: &Path, remote: &Remote) -> Result<String> {
    let downloads = mods_dir.join(".downloads");
    fs::create_dir_all(&downloads)?;
    let zip = downloads.join(&remote.file);
    download(remote, &zip)?;
    let result = install_zip(mods_dir, remote, &zip);
    let _ = fs::remove_file(&zip);
    result
}

fn install_zip(mods_dir: &Path, remote: &Remote, zip: &Path) -> Result<String> {
    let mut mods = Mods::open(mods_dir)?;
    let old_id = remote.id.clone().or_else(|| {
        mods.ids().into_iter().find(|id| source_of(&mods_dir.join(id)).is_some_and(|s| s.repo == remote.repo))
    });
    let old = old_id.map(|id| mods_dir.join(id)).filter(|f| f.is_dir());
    let kept = old.as_deref().map(keep_files).unwrap_or_default();
    let fresh = old.is_none();
    let id = mods.install(zip, false, true)?;
    let folder = mods_dir.join(&id);
    for (rel, bytes) in kept {
        let target = folder.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(target, bytes)?;
    }
    if fresh && read_manifest(&folder).map(|m| m.default_enabled.unwrap_or(true)).unwrap_or(true) {
        mods.set_enabled(&id, true)?;
    }
    fs::write(folder.join(SOURCE_FILE), toml::to_string(&Source { repo: remote.repo.clone(), tag: remote.tag.clone() })?)?;
    mods.save()?;
    Ok(id)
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
        done.push(install(mods_dir, remote)?);
    }
    for update in check.updates.iter().filter(|u| u.remote.repo == STOCK_REPO) {
        done.push(install(mods_dir, &update.remote)?);
    }
    Ok(done)
}
