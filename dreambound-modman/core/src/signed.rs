// signed mod index, only for our own page
// root key (offline) signs signers.toml, a signer's key signs index.toml
// ssh signatures, the namespace keeps either key from being good for anything else

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use ssh_key::{PublicKey, SshSig};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

// sign.py setup writes this one, empty = nothing from our page installs
pub const ROOT: &str = include_str!("../mods-root.pub");
const INDEX: &str = "dreambound-mods";
const SIGNERS: &str = "dreambound-mods-signers";
const SEEN_FILE: &str = ".signed.toml";

pub struct Files<'a> {
    pub index: &'a str,
    pub index_sig: &'a str,
    pub signers: &'a str,
    pub signers_sig: &'a str,
}

#[derive(Deserialize)]
struct Signers {
    serial: u64,
    // unix seconds
    until: u64,
    #[serde(default)]
    signer: Vec<Signer>,
}

#[derive(Deserialize)]
struct Signer {
    name: String,
    key: String,
}

#[derive(Deserialize)]
struct Serial {
    serial: u64,
}

// newest serials so far, an old signed list doesn't come back
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    #[serde(default)]
    index: u64,
    #[serde(default)]
    signers: u64,
}

impl Seen {
    pub fn load(mods_dir: &Path) -> Self {
        fs::read_to_string(mods_dir.join(SEEN_FILE)).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, mods_dir: &Path) -> Result<()> {
        if !mods_dir.is_dir() {
            return Ok(());
        }
        let tmp = mods_dir.join(format!("{SEEN_FILE}.tmp"));
        fs::write(&tmp, toml::to_string(self)?)?;
        fs::rename(&tmp, mods_dir.join(SEEN_FILE))?;
        Ok(())
    }
}

fn good(key: &str, namespace: &str, text: &str, sig: &str) -> Result<()> {
    let key = PublicKey::from_openssh(key.trim()).context("bad key")?;
    let sig = SshSig::from_pem(sig.trim()).context("bad signature file")?;
    key.verify(namespace, text.as_bytes(), &sig).map_err(|_| anyhow!("signature doesn't match"))
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// name of who signed it
pub fn check(root: &str, files: &Files, seen: &Seen, now: u64) -> Result<(String, Seen)> {
    if root.trim().is_empty() {
        bail!("this launcher was built without the mod signing key");
    }
    good(root, SIGNERS, files.signers, files.signers_sig).context("the list of signers is NOT signed by us")?;
    let signers: Signers = toml::from_str(files.signers)?;
    if signers.serial < seen.signers {
        bail!("the list of signers is older than the last one");
    }
    if signers.until < now {
        bail!("the list of signers ran out");
    }
    let Some(who) = signers.signer.iter().find(|s| good(&s.key, INDEX, files.index, files.index_sig).is_ok()) else {
        bail!("the mod list is NOT signed by us, don't install anything from it");
    };
    let index: Serial = toml::from_str(files.index).context("mod list has no serial")?;
    if index.serial < seen.index {
        bail!("the mod list is older than the last one");
    }
    Ok((who.name.clone(), Seen { index: index.serial, signers: signers.serial }))
}

// empty key = nobody gets our mods, so that never ships
const _: () = assert!(cfg!(debug_assertions) || !ROOT.is_empty(), "core/mods-root.pub is empty, run sign.py setup");

#[cfg(test)]
mod tests {
    use super::*;

    // throwaway keys
    const KEY: &str = include_str!("../testdata/signed/root.pub");
    const STRANGER: &str = include_str!("../testdata/signed/stranger.pub");
    const STRANGER_SIG: &str = include_str!("../testdata/signed/stranger.sig");

    fn files() -> Files<'static> {
        Files {
            index: include_str!("../testdata/signed/index.toml"),
            index_sig: include_str!("../testdata/signed/index.toml.sig"),
            signers: include_str!("../testdata/signed/signers.toml"),
            signers_sig: include_str!("../testdata/signed/signers.toml.sig"),
        }
    }

    fn day() -> u64 {
        toml::from_str::<Serial>(files().signers).unwrap().serial
    }

    #[test]
    fn signed_list_is_fine() {
        let (who, seen) = check(KEY, &files(), &Seen::default(), day()).unwrap();
        assert_eq!(who, "jw");
        assert!(seen.index > 0 && seen.signers > 0);
        assert!(check(KEY, &files(), &seen, day()).is_ok());
    }

    #[test]
    fn anything_else_is_not() {
        let no = |key: &str, f: Files, seen: Seen, now: u64| assert!(check(key, &f, &seen, now).is_err());
        let old = Seen::default;
        let changed = files().index.replacen("sha256 = \"", "sha256 = \"0", 1);
        no(KEY, Files { index: &changed, ..files() }, old(), day());
        let more = format!("{}\n[[signer]]\nname = \"x\"\nkey = \"{}\"\n", files().signers, STRANGER.trim());
        no(KEY, Files { signers: &more, index_sig: STRANGER_SIG, ..files() }, old(), day());
        no(KEY, Files { index_sig: STRANGER_SIG, ..files() }, old(), day());
        // right key, signature made for something else
        no(KEY, Files { index: files().signers, index_sig: files().signers_sig, ..files() }, old(), day());
        no(KEY, Files { index_sig: "", ..files() }, old(), day());
        no(STRANGER, files(), old(), day());
        no("", files(), old(), day());
        // replayed old lists, list of signers ran out
        no(KEY, files(), Seen { index: u64::MAX, signers: 0 }, day());
        no(KEY, files(), Seen { index: 0, signers: u64::MAX }, day());
        no(KEY, files(), old(), day() + 366 * 86400);
    }
}
