//! What outlives a restart: the two languages, in `traducteur.json` in
//! `$XDG_STATE_HOME/mochi`, and the models, in `$XDG_DATA_HOME/traducteur`.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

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
        Self::new(folder("XDG_STATE_HOME", ".local/state").join("mochi"))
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
}

/// Where the models go: `~/.local/share/traducteur`.
pub fn models() -> PathBuf {
    folder("XDG_DATA_HOME", ".local/share").join("traducteur")
}

/// The folder a variable names, or the usual one in the home.
fn folder(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(usual))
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
