//! Translates on this computer with the models Firefox translates pages with.
//! There is one from each language into English and one back, so other pairs go
//! through English. A model comes from the network once, the first time a text
//! needs it; the texts themselves stay here.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use fxtranslate::cache::verify_and_decompress;
use fxtranslate::engine::Engine;
use fxtranslate::segment::{IcuSegmenter, Segmenter, reassemble};
use tokio::sync::Mutex;

use crate::programs::{Request, Translation, command, first_line, run};
use crate::{detect, languages};

/// Where the models are, by their name in the catalog: a copy, since Mozilla's
/// server is meant for Firefox.
const HOST: &str = "https://github.com/Xonex5/mochi-traducteur/releases/download/models-1/";
/// The models: see `models/update.py`, which writes it.
const CATALOG: &str = include_str!("../models/catalog.tsv");
/// The longest a file may take, for the slowest line.
const DOWNLOADING: Duration = Duration::from_secs(3600);
const PROGRESS: Duration = Duration::from_millis(300);
/// A line shorter than this ends where its author wanted it to.
const WRAPPED: usize = 30;
const MOST_WORKERS: usize = 8;

/// A model file, as the catalog has it.
#[derive(Debug, Clone, Copy)]
struct File {
    from: &'static str,
    into: &'static str,
    kind: &'static str,
    /// Its size compressed, as it's downloaded.
    size: u64,
    /// The SHA-256 of what's inside.
    hash: &'static str,
    name: &'static str,
}

static FILES: LazyLock<Vec<File>> = LazyLock::new(|| {
    let file = |line: &'static str| {
        let mut columns = line.split('\t');
        Some(File {
            from: columns.next()?,
            into: columns.next()?,
            kind: columns.next()?,
            size: columns.next()?.parse().ok()?,
            hash: columns.next()?,
            name: columns.next()?,
        })
    };
    CATALOG.lines().filter_map(file).collect()
});

#[derive(Debug, Clone)]
pub struct Firefox {
    curl: Vec<String>,
    /// A folder for each model, like `de-en`.
    dir: PathBuf,
    /// Held while downloading, so that two texts never get the same model twice.
    downloading: Arc<Mutex<()>>,
}

impl Firefox {
    pub fn new(curl: Vec<String>, dir: PathBuf) -> Self {
        Self {
            curl,
            dir,
            downloading: Arc::default(),
        }
    }

    /// The models on this computer, the space they take, and their folder.
    pub fn kept(&self) -> String {
        let mut names = Vec::new();
        let mut size = 0;
        for file in FILES.iter() {
            if let Ok(kept) = self.path(file).metadata() {
                size += kept.len();
                if file.kind == "model" {
                    names.push(format!("{}-{}", file.from, file.into));
                }
            }
        }
        if names.is_empty() {
            return "none yet".to_owned();
        }
        let (names, dir) = (names.join(" "), self.dir.display());
        format!("{names}, {} MB in {dir}", megabytes(size))
    }

    /// Translates, and says with `say` how far a download is.
    pub async fn translate(
        &self,
        request: &Request,
        say: impl Fn(String),
    ) -> Result<Translation, String> {
        let from = match &request.from {
            Some(from) => languages::known(from).ok_or("no language has this code")?,
            None => {
                let (text, into, other) = (
                    request.text.clone(),
                    request.into.clone(),
                    request.other.clone(),
                );
                blocking(move || detect::language(&text, [&into, &other])).await?
            }
        };
        let into = languages::known(request.target(from)).ok_or("no language has this code")?;
        let steps = match (from, into) {
            ("en", _) | (_, "en") => vec![(from, into)],
            _ => vec![(from, "en"), ("en", into)],
        };
        self.download(&steps, &say).await?;

        let mut models = Vec::new();
        for (from, into) in steps {
            let path = |kinds: [&str; 2]| {
                let file = files(from, into).find(|file| kinds.contains(&file.kind));
                file.map(|file| self.path(file))
                    .ok_or_else(|| format!("there is no model from {from} into {into}"))
            };
            models.push([
                path(["model"; 2])?,
                path(["vocab", "srcvocab"])?,
                path(["vocab", "trgvocab"])?,
            ]);
        }
        let text = join_lines(&request.text);
        // Stops the work when the caller gives up on it.
        let stop = Stop::default();
        let stopped = Arc::clone(&stop.0);
        let text = blocking(move || {
            let load = |[model, from, into]: [PathBuf; 3]| Engine::load_mmapped(model, from, into);
            let engines = models
                .into_iter()
                .map(load)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("a model can't be read: {error}"))?;
            Ok(translate(&engines, &text, &stopped, spaced(into)))
        })
        .await?;
        Ok(Translation {
            text,
            from: from.to_owned(),
            into: into.to_owned(),
            engine: "on this computer",
        })
    }

    fn path(&self, file: &File) -> PathBuf {
        let folder = self.dir.join(format!("{}-{}", file.from, file.into));
        folder.join(format!("{}.{}", &file.hash[..16], file.kind))
    }

    /// Gets the models that aren't here yet.
    async fn download(&self, steps: &[(&str, &str)], say: &impl Fn(String)) -> Result<(), String> {
        let missing = || {
            let files = steps.iter().flat_map(|(from, into)| files(from, into));
            files
                .filter(|file| !self.path(file).is_file())
                .collect::<Vec<_>>()
        };
        if missing().is_empty() {
            return Ok(());
        }
        let _alone = self.downloading.lock().await;
        let missing = missing();
        let total: u64 = missing.iter().map(|file| file.size).sum();
        let mut names: Vec<String> = Vec::new();
        for file in &missing {
            let foreign = if file.from == "en" {
                file.into
            } else {
                file.from
            };
            let name = languages::spoken(foreign);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let names = names.join(" and ");
        let mut done = 0;
        for file in missing {
            let progress = |now: u64| {
                let (done, total) = (megabytes(done + now), megabytes(total));
                say(format!("Downloading {names}, {done} of {total} MB"));
            };
            self.get(file, progress)
                .await
                .map_err(|problem| format!("can't download {names}: {problem}"))?;
            done += file.size;
        }
        Ok(())
    }

    async fn get(&self, file: &File, progress: impl Fn(u64)) -> Result<(), String> {
        let path = self.path(file);
        let folder = path.parent().unwrap_or(&self.dir);
        std::fs::create_dir_all(folder).map_err(|error| unwritable(folder, &error))?;
        let part = Part(path.with_extension("part"));
        let mut command = command(&self.curl);
        command
            .args(["-fsSL", "--proto", "=https", "--retry", "2"])
            // Gives up on a line that went quiet.
            .args(["--speed-limit", "1000", "--speed-time", "30", "-o"])
            .arg(&part.0)
            .arg(format!("{HOST}{}", file.name));
        let ran = run(command, "curl", Vec::new(), DOWNLOADING);
        tokio::pin!(ran);
        let mut tick = tokio::time::interval(PROGRESS);
        let printed = loop {
            tokio::select! {
                printed = &mut ran => break printed?,
                _ = tick.tick() => progress(part.0.metadata().map_or(0, |part| part.len())),
            }
        };
        if !printed.status.success() {
            let said = first_line(&printed.stderr).unwrap_or_else(|| printed.status.to_string());
            return Err(said.trim_start_matches("curl: ").to_owned());
        }
        let hash = file.hash;
        blocking(move || {
            let read = std::fs::read(&part.0).map_err(|error| error.to_string())?;
            let model = verify_and_decompress(&read, Some(hash))
                .map_err(|error| format!("the file is damaged ({error})"))?;
            std::fs::write(&part.0, model)
                .and_then(|()| std::fs::rename(&part.0, &path))
                .map_err(|error| unwritable(&path, &error))?;
            clean(&path);
            Ok(())
        })
        .await
    }
}

/// The files of one model.
fn files(from: &str, into: &str) -> impl Iterator<Item = &'static File> {
    FILES
        .iter()
        .filter(move |file| file.from == from && file.into == into)
}

/// Removes what an older catalog had in the folder of a new file.
fn clean(new: &Path) {
    let current = |path: &Path| {
        path.file_stem().is_some_and(|stem| {
            FILES
                .iter()
                .any(|file| stem.to_str() == Some(&file.hash[..16]))
        })
    };
    let folder = new.parent().and_then(|folder| folder.read_dir().ok());
    for entry in folder.into_iter().flatten().flatten() {
        if !current(&entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// A download, removed unless it was renamed.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Tells the threads to stop once dropped.
#[derive(Default)]
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

fn unwritable(path: &Path, error: &std::io::Error) -> String {
    format!("cannot write in {}: {error}", path.display())
}

/// Runs what takes the processor for a while.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let work = || {
        let done = work();
        give_memory_back();
        done
    };
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("the translation failed: {error}"))?
}

/// The C library keeps what the models used for the next time: 90 MB, for a
/// plugin that waits most of the day.
fn give_memory_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: it only returns memory nothing uses, from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Whether sentences in a language have spaces between them.
fn spaced(code: &str) -> bool {
    !matches!(code, "ja" | "th" | "zh-hans" | "zh-hant")
}

/// Puts the sentences of a text through the models, several at a time.
/// `spaced` is whether the sentences it makes need spaces between them.
fn translate(engines: &[Engine], text: &str, stopped: &AtomicBool, spaced: bool) -> String {
    let spans = IcuSegmenter::new().sentences(text);
    let done: Vec<OnceLock<String>> = spans.iter().map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        loop {
            let place = next.fetch_add(1, Ordering::Relaxed);
            let Some(span) = spans.get(place) else { return };
            if stopped.load(Ordering::Relaxed) {
                return;
            }
            let mut sentence = span.of(text).to_owned();
            // The models make things up for a line of dashes or numbers.
            if sentence.chars().any(char::is_alphabetic) {
                for engine in engines {
                    sentence = characters(&engine.translate_long(&sentence));
                }
            }
            let _ = done[place].set(sentence);
        }
    };
    // Half of the processor, so the rest of the computer doesn't wait.
    let half = std::thread::available_parallelism().map_or(1, |all| all.get().div_ceil(2));
    std::thread::scope(|scope| {
        for _ in 1..half.min(MOST_WORKERS).min(spans.len()) {
            scope.spawn(work);
        }
        work();
    });
    let done: Vec<String> = done
        .into_iter()
        .enumerate()
        .map(|(place, sentence)| {
            let sentence = sentence.into_inner().unwrap_or_default();
            let touches = place > 0 && spans[place - 1].end == spans[place].start;
            if touches && spaced {
                format!(" {sentence}")
            } else {
                sentence
            }
        })
        .collect();
    reassemble(text, &spans, &done)
}

/// Joins the lines that were only cut to fit a page or a window. The models
/// take a line for a whole sentence.
fn join_lines(text: &str) -> String {
    let mut joined = String::with_capacity(text.len());
    let mut last = "";
    for (place, line) in text.lines().enumerate() {
        let goes_on = last.trim().chars().count() >= WRAPPED
            && last
                .trim_end()
                .ends_with(|c: char| c.is_alphanumeric() || c == ',')
            && line.trim_start().starts_with(char::is_lowercase);
        if goes_on {
            joined.truncate(joined.trim_end().len());
            joined.push(' ');
            joined.push_str(line.trim_start());
        } else {
            if place > 0 {
                joined.push('\n');
            }
            joined.push_str(line);
        }
        last = line;
    }
    joined
}

/// Writes the characters a model spelled out byte by byte, like `<0x60>` for a
/// backquote: the ones its vocabulary doesn't have.
fn characters(text: &str) -> String {
    let byte = |rest: &str| {
        let hex = rest.strip_prefix("<0x")?.get(..3)?.strip_suffix('>')?;
        u8::from_str_radix(hex, 16).ok()
    };
    let mut written = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<0x") {
        written.push_str(&rest[..start]);
        rest = &rest[start..];
        let mut bytes = Vec::new();
        while let Some(next) = byte(rest) {
            bytes.push(next);
            rest = &rest["<0x00>".len()..];
        }
        if bytes.is_empty() {
            written.push_str("<0x");
            rest = &rest["<0x".len()..];
        } else {
            written.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    written.push_str(rest);
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_a_whole_model_both_ways_for_every_language() {
        for (code, _) in languages::LANGUAGES {
            if *code == "en" {
                continue;
            }
            for (from, into) in [(*code, "en"), ("en", *code)] {
                let kinds: Vec<&str> = files(from, into).map(|file| file.kind).collect();
                assert!(
                    kinds == ["model", "vocab"] || kinds == ["model", "srcvocab", "trgvocab"],
                    "{from}-{into}: {kinds:?}"
                );
            }
        }
        let rows = CATALOG.lines().count();
        assert_eq!(FILES.len(), rows);
        assert!(FILES.iter().all(|file| file.hash.len() == 64));
    }

    #[test]
    fn bytes_become_characters_again() {
        assert_eq!(characters("a <0x3C> b"), "a < b");
        assert_eq!(
            characters("<0xF0><0x9F><0x8E><0x89> 5 <0xE2><0x82><0xAC>"),
            "🎉 5 €"
        );
        assert_eq!(characters("<0x> <0xZZ> <0xé"), "<0x> <0xZZ> <0xé");
        assert_eq!(characters("rien"), "rien");
    }

    #[test]
    fn only_lines_cut_to_fit_are_joined() {
        assert_eq!(
            join_lines(
                "The meeting that was planned for tomorrow\n  has been moved to Friday.\nSee you"
            ),
            "The meeting that was planned for tomorrow has been moved to Friday.\nSee you"
        );
        for kept in [
            "apples\npears",
            "\n\nA line that is long enough to be a cut one\n\nand a paragraph",
            "A line that is long enough to be a cut one.\nand another",
            "A line that is long enough to be a cut one\n- a list",
        ] {
            assert_eq!(join_lines(kept), kept);
        }
    }
}
