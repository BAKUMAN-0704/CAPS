use crate::music::track::{SOURCE_LOCAL, Track};
use serde::{Deserialize, Serialize};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

const MAX_PERSISTED_QUEUE: usize = 500;
const DEFAULT_TAB: &str = "lyrics";
const DEFAULT_LANGUAGE: &str = "zh";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub opacity: u32,
    pub volume: u32,
    /// Scale of the capsule and its panel, in percent. It was called
    /// `island_size` before the app settled on "capsule"; the alias keeps state
    /// files written by those versions readable.
    #[serde(alias = "island_size")]
    pub capsule_size: u32,
    pub random_count: u32,
    pub active_tab: String,
    pub follow_smtc: bool,
    pub local_music_folder: String,
    pub language: String,
    /// Top-left of the window, in physical pixels, after the user dragged the
    /// capsule. `None` means "top centre of the primary display".
    pub window_position: Option<(f32, f32)>,
    /// Latin/UI family override. `None` keeps the platform's own UI face.
    pub latin_font: Option<String>,
    /// Han family override. `None` keeps the platform's Han companion for the
    /// UI face, which is what makes mixed lines render as one typeface.
    pub han_font: Option<String>,
    /// What plays after the current track ends; see `mode::PlayOrder`.
    pub play_order: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub settings: AppSettings,
    pub queue: Vec<Track>,
    pub current_index: Option<usize>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            opacity: 92,
            volume: 100,
            capsule_size: 100,
            random_count: 50,
            active_tab: DEFAULT_TAB.to_string(),
            follow_smtc: true,
            local_music_folder: String::new(),
            language: DEFAULT_LANGUAGE.to_string(),
            window_position: None,
            latin_font: None,
            han_font: None,
            play_order: "all".to_string(),
        }
    }
}

/// Cleans a family name coming from the state file. An empty or blank name
/// means "no override", so a hand-edited file cannot blank out the typeface.
fn normalized_family(family: Option<String>) -> Option<String> {
    family
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

impl AppSettings {
    fn normalized(mut self) -> Self {
        // The surface may be faded to nothing: the palette keeps the text white,
        // so the capsule stays readable over whatever is behind it. Only the
        // ends of the range are enforced.
        self.opacity = self.opacity.min(100);
        self.volume = self.volume.clamp(0, 100);
        self.capsule_size = self.capsule_size.clamp(85, 150);
        self.random_count = self.random_count.clamp(1, 999);
        if !matches!(
            self.active_tab.as_str(),
            "lyrics" | "search" | "queue" | "settings"
        ) {
            self.active_tab = DEFAULT_TAB.to_string();
        }
        if !matches!(self.language.as_str(), "en" | "zh") {
            self.language = DEFAULT_LANGUAGE.to_string();
        }
        self.latin_font = normalized_family(self.latin_font);
        self.han_font = normalized_family(self.han_font);
        if !matches!(
            self.play_order.as_str(),
            "sequential" | "all" | "one" | "shuffle"
        ) {
            self.play_order = "all".to_string();
        }
        self
    }
}

impl AppState {
    pub fn normalized(mut self) -> Self {
        self.settings = self.settings.normalized();
        if self
            .current_index
            .is_some_and(|index| index >= self.queue.len())
        {
            self.current_index = None;
        }
        self
    }
}

pub fn load_state() -> AppState {
    let Some(path) = state_path() else {
        return AppState::default();
    };
    let Ok(bytes) = fs::read(&path) else {
        return AppState::default();
    };
    let text = String::from_utf8_lossy(strip_bom(&bytes));
    match serde_json::from_str::<AppState>(&text) {
        Ok(state) => state.normalized(),
        Err(err) => {
            log::error!("Could not read {}: {err}", path.display());
            // Keep the unreadable file. Hand-edited state (an editor that adds a
            // byte order mark, a half-written file) must not be silently
            // replaced by defaults, because the next save would erase the queue.
            let _ = fs::write(path.with_extension("invalid.json"), &bytes);
            AppState::default()
        }
    }
}

/// Editors on Windows like to prefix UTF-8 with a byte order mark, which
/// `serde_json` rejects outright. Stripping it here keeps a hand-edited
/// `state.json` from looking like a corrupt one.
fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

pub fn save_state_parts(settings: AppSettings, queue: &[Track], current_index: Option<usize>) {
    let Some(path) = state_path() else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let state = persisted_state(settings, queue, current_index);
    if let Ok(text) = serde_json::to_string_pretty(&state) {
        let _ = fs::write(path, text);
    }
}

fn persisted_state(
    settings: AppSettings,
    queue: &[Track],
    current_index: Option<usize>,
) -> AppState {
    let mut persisted_queue = Vec::with_capacity(queue.len().min(MAX_PERSISTED_QUEUE));
    let mut persisted_index = None;

    for (source_index, track) in queue.iter().enumerate() {
        if track.source == SOURCE_LOCAL {
            continue;
        }
        if persisted_queue.len() >= MAX_PERSISTED_QUEUE {
            break;
        }
        if current_index == Some(source_index) {
            persisted_index = Some(persisted_queue.len());
        }
        persisted_queue.push(track.to_owned());
    }

    AppState {
        settings: settings.normalized(),
        queue: persisted_queue,
        current_index: persisted_index,
    }
}

#[allow(dead_code)]
pub fn clean_song_cache() -> Result<(), String> {
    let Some(path) = song_cache_path() else {
        return Err("Song cache path is not available.".to_string());
    };
    if !path.exists() {
        return Ok(());
    }
    fs::remove_dir_all(path).map_err(|err| format!("Song cache cleanup failed: {err}"))
}

pub fn song_cache_file(source: &str, id: &str) -> Option<PathBuf> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    id.hash(&mut hasher);
    Some(song_cache_path()?.join(format!("{:016x}.audio", hasher.finish())))
}

pub fn cover_cache_path() -> Option<PathBuf> {
    Some(app_dir()?.join("cover-cache"))
}

fn app_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())?;
    Some(base.join("CAPS"))
}

/// Only a held lock indicates another instance. The empty file can outlive
/// a crash, and closing the guard automatically releases the lock.
#[cfg(windows)]
pub fn lock_instance() -> std::io::Result<Option<fs::File>> {
    let dir = app_dir().ok_or_else(|| std::io::Error::other("No application directory"))?;
    fs::create_dir_all(&dir)?;
    lock_instance_file(&dir.join("instance.lock"))
}

#[cfg(windows)]
fn lock_instance_file(path: &std::path::Path) -> std::io::Result<Option<fs::File>> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(err)) => Err(err),
    }
}

fn state_path() -> Option<PathBuf> {
    Some(app_dir()?.join("state.json"))
}

fn song_cache_path() -> Option<PathBuf> {
    Some(app_dir()?.join("song-cache"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn instance_lock_rejects_duplicates_and_allows_restart() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("caps-{}-{nonce}.lock", std::process::id()));
        let first = lock_instance_file(&path).unwrap().unwrap();
        assert!(lock_instance_file(&path).unwrap().is_none());
        drop(first);
        let restarted = lock_instance_file(&path).unwrap().unwrap();
        drop(restarted);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_or_invalid_settings_open_lyrics_in_chinese() {
        for input in [r#"{}"#, r#"{"active_tab":"unknown","language":"unknown"}"#] {
            let settings = serde_json::from_str::<AppSettings>(input)
                .unwrap()
                .normalized();
            assert!(settings.follow_smtc);
            assert_eq!(settings.active_tab, "lyrics");
            assert_eq!(settings.language, "zh");
        }
    }

    #[test]
    fn old_state_keeps_preferences_and_queue_and_enables_smtc() {
        let input = r#"{
            "settings":{"island_size":120,"active_tab":"queue","language":"en","obsolete":true},
            "queue":[{"id":"123","name":"Song","artist":"Artist","album":"","cover":""}],
            "current_index":0
        }"#;
        let state = serde_json::from_str::<AppState>(input)
            .unwrap()
            .normalized();
        assert!(state.settings.follow_smtc);
        assert_eq!(state.settings.capsule_size, 120);
        assert_eq!(state.settings.active_tab, "queue");
        assert_eq!(state.settings.language, "en");
        assert_eq!(state.current_index, Some(0));
        assert_eq!(state.queue[0].id, "123");
        assert!(!serde_json::to_string(&state).unwrap().contains("obsolete"));
    }

    #[test]
    fn remembers_disabling_smtc_on_the_lyrics_tab() {
        let settings = AppSettings {
            follow_smtc: false,
            ..AppSettings::default()
        };
        let state = persisted_state(settings, &[], None);
        let restored: AppState =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(!restored.settings.follow_smtc);
        assert_eq!(restored.settings.active_tab, "lyrics");
    }
}
