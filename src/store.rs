//! What outlives a restart: the two languages, in `traducteur.json` in
//! `$XDG_STATE_HOME/mochi`, and the DeepL key next to it in `traducteur.key`,
//! which only this user can read.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::engines::Key;
use crate::languages;

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub into: String,
    pub other: String,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// `~/.local/state/mochi`, where Mochi keeps its own.
    pub fn home() -> Self {
        let state = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")
            });
        Self::new(state.join("mochi"))
    }

    pub fn pair(&self) -> Pair {
        let kept = read::<Pair>(&self.dir.join("traducteur.json")).and_then(|pair| {
            Some(Pair {
                into: languages::known(&pair.into)?.to_owned(),
                other: languages::known(&pair.other)?.to_owned(),
            })
        });
        // Two of the same, written by hand, would translate nothing.
        let kept = kept.filter(|pair| languages::base(&pair.into) != languages::base(&pair.other));
        kept.unwrap_or_else(|| {
            let (into, other) = languages::from_locale();
            Pair {
                into: into.to_owned(),
                other: other.to_owned(),
            }
        })
    }

    pub fn keep_pair(&self, pair: &Pair) -> Result<(), String> {
        write(&self.dir.join("traducteur.json"), pair)
    }

    pub fn key(&self) -> Option<Key> {
        read(&self.dir.join("traducteur.key"))
    }

    /// Keeps the key, or with `None` deletes it.
    pub fn keep_key(&self, key: Option<&Key>) -> Result<(), String> {
        let path = self.dir.join("traducteur.key");
        match key {
            Some(key) => write(&path, key),
            None => match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("cannot delete {}: {error}", path.display()))
                }
                _ => Ok(()),
            },
        }
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes a new file that only this user can read, then puts it in place.
fn write(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let new = path.with_extension("new");
    let written = (|| {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // One left by a crash could have other permissions.
        let _ = std::fs::remove_file(&new);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&serde_json::to_vec(value)?)?;
        std::fs::rename(&new, path)
    })();
    written.map_err(|error: std::io::Error| format!("cannot write {}: {error}", path.display()))
}
