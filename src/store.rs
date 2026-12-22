//! Where things live on disk: settings, the song library, and exports.

use crate::song::{Song, LANES};
use crate::synth::{wav, Render};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where the model server is. Empty = look in the usual places.
    pub server: String,
    /// Which of the server's models to use, if it has several.
    pub model: String,
    /// The model file to start llama-server with.
    pub gguf: String,
    pub llama_server: String,
    /// Start that model by itself when no server is running.
    pub autostart: bool,
    pub export_dir: String,
    pub length: usize,
    /// The song that was open last.
    pub last: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            server: String::new(),
            model: String::new(),
            gguf: String::new(),
            llama_server: String::new(),
            autostart: false,
            export_dir: home().join("Music").join("LlamaTunes").display().to_string(),
            length: 1,
            last: String::new(),
        }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| ".".into())
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LLAMATUNES_DATA") {
        return d.into();
    }
    if cfg!(windows) {
        if let Some(d) = std::env::var_os("APPDATA") {
            return PathBuf::from(d).join("LlamaTunes");
        }
    }
    if cfg!(target_os = "macos") {
        return home().join("Library/Application Support/LlamaTunes");
    }
    match std::env::var_os("XDG_DATA_HOME") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("llamatunes"),
        _ => home().join(".local/share/llamatunes"),
    }
}

/// Write through a temporary file, so a crash can't leave half a song.
fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Couldn't save {}: {e}", path.display());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(fail)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".part");
    std::fs::write(&tmp, data).map_err(fail)?;
    std::fs::rename(&tmp, path).map_err(fail)
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(data_dir().join("settings.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> Result<(), String> {
        write(&data_dir().join("settings.json"), serde_json::to_string_pretty(self).unwrap_or_default().as_bytes())
    }
}

/// A title as a safe file name.
pub fn file_name(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { ' ' }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() { "Untitled".into() } else { s }
}

pub fn songs_dir() -> PathBuf {
    data_dir().join("songs")
}

/// Every saved song, newest first.
pub fn songs() -> Vec<(PathBuf, String)> {
    let mut v: Vec<_> = std::fs::read_dir(songs_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let title = Song::load(&std::fs::read_to_string(e.path()).ok()?).ok()?.title;
            Some((e.metadata().and_then(|m| m.modified()).ok()?, e.path(), title))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, p, t)| (p, t)).collect()
}

/// A path no other song uses yet.
pub fn new_path(song: &Song) -> PathBuf {
    let name = file_name(&song.title);
    (1..)
        .map(|n| songs_dir().join(if n == 1 { format!("{name}.json") } else { format!("{name} {n}.json") }))
        .find(|p| !p.exists())
        .expect("some number is free")
}

pub fn save_song(path: &Path, song: &Song) -> Result<(), String> {
    let text = song.to_json();
    // leave unchanged files alone, so looking at a song doesn't reorder the list
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    write(path, text.as_bytes())
}

/// Removed songs go to a `removed` folder rather than being erased.
pub fn remove_song(path: &Path) -> Result<(), String> {
    let dir = songs_dir().join("removed");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = path.file_name().unwrap_or_default();
    let mut to = dir.join(name);
    let mut n = 2;
    while to.exists() {
        to = dir.join(format!("{n} {}", name.to_string_lossy()));
        n += 1;
    }
    std::fs::rename(path, to).map_err(|e| format!("Couldn't remove the song: {e}"))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Export {
    Mix,
    Stems,
    Midi,
}

/// Returns what was written, for the status line.
pub fn export(what: Export, dir: &str, song: &Song, r: &Render) -> Result<PathBuf, String> {
    let dir = match dir.trim().strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(dir.trim()),
    };
    let name = file_name(&song.title);
    match what {
        Export::Mix => {
            let p = dir.join(format!("{name}.wav"));
            write(&p, &wav(&r.mix(std::array::from_fn(|i| song.mix.gain(i)))))?;
            Ok(p)
        }
        Export::Midi => {
            let p = dir.join(format!("{name}.mid"));
            write(&p, &crate::midi::write(song, &r.score))?;
            Ok(p)
        }
        Export::Stems => {
            let d = dir.join(format!("{name} stems"));
            for (stem, lane) in r.stems.iter().zip(LANES) {
                write(&d.join(format!("{lane}.wav")), &wav(stem))?;
            }
            Ok(d)
        }
    }
}
