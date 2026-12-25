// mods from other people that we read and approved, comes with the signed index
// netplay reads the same file

use crate::{read_manifest, valid_id};
use anyhow::Result;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const FILE: &str = ".trusted.txt";

#[derive(Debug, Clone, Deserialize)]
pub struct Trusted {
    pub id: String,
    pub version: String,
    pub sha256: String,
}

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// the whole list every time, a mod we take off is gone from here too
pub fn save(mods_dir: &Path, list: &[Trusted]) -> Result<()> {
    let ok = |t: &&Trusted| valid_id(&t.id) && hex64(&t.sha256) && !t.version.is_empty() && !t.version.contains(char::is_whitespace);
    let text: String = list.iter().filter(ok).map(|t| format!("{} {} {}\n", t.id, t.version, t.sha256)).collect();
    let path = mods_dir.join(FILE);
    if !mods_dir.is_dir() || fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    let tmp = mods_dir.join(format!("{FILE}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// this exact version of it, byte for byte
pub fn approved(mods_dir: &Path, id: &str, folder: &Path) -> bool {
    let Ok(text) = fs::read_to_string(mods_dir.join(FILE)) else { return false };
    let wanted: Vec<&str> = text
        .lines()
        .filter_map(|l| {
            let mut p = l.split(' ');
            (p.next() == Some(id)).then(|| p.nth(1)).flatten()
        })
        .collect();
    !wanted.is_empty() && digest(folder).is_ok_and(|d| wanted.contains(&d.as_str()))
}

// sha256 over path, 0, size as 8 bytes, data of every file, same as trusted.py and netplay's mods.cpp
fn digest(folder: &Path) -> Result<String> {
    let mut keep = read_manifest(folder)?.keep;
    keep.push(".source.toml".into());
    let mut files = BTreeMap::new();
    list(folder, "", &mut files)?;
    let mut sha = Sha256::new();
    for (name, path) in files.iter().filter(|(name, _)| !keep.contains(name)) {
        let data = fs::read(path)?;
        sha.update(name.as_bytes());
        sha.update([0]);
        sha.update((data.len() as u64).to_le_bytes());
        sha.update(&data);
    }
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn list(dir: &Path, prefix: &str, out: &mut BTreeMap<String, std::path::PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| anyhow::anyhow!("odd file name"))?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            anyhow::bail!("link in the mod");
        }
        if kind.is_dir() {
            list(&entry.path(), &format!("{prefix}{name}/"), out)?;
        } else {
            out.insert(format!("{prefix}{name}"), entry.path());
        }
    }
    Ok(())
}
