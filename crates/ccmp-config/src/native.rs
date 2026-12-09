//! Version-independent settings for the GPUI desktop profile.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

const SETTINGS_LIMIT: u64 = 1024 * 1024;
/// Maximum number of comparisons offered on the home page.
pub const RECENT_LIMIT: usize = 10;

/// Theme selection before resolving the current operating-system appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeTheme {
    /// Use the window's system appearance.
    #[default]
    System,
    /// Always use light colors.
    Light,
    /// Always use dark colors.
    Dark,
}

/// Language for the native interface, stored independently of the web profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum NativeLanguage {
    /// English.
    #[serde(rename = "en")]
    English,
    /// Simplified Chinese.
    #[serde(rename = "zh-CN")]
    Chinese,
    /// Use the operating system's first supported preferred language.
    #[default]
    #[serde(rename = "system", other)]
    System,
}

/// Settings common to every text pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextPreferences {
    /// Display long logical lines on several rows.
    pub wrap: bool,
    /// Show logical line numbers in the gutter.
    pub line_numbers: bool,
    /// Tint the active line.
    pub active_line: bool,
    /// Show marks for spaces and tabs.
    pub whitespace: bool,
    /// Add display-only padding to align corresponding diff rows.
    pub align_changes: bool,
    /// Font size in logical pixels.
    pub font_size: u8,
    /// Spaces per visual tab stop.
    pub tab_width: u8,
    /// Color recognized source files under the large-file thresholds.
    pub syntax_highlight: bool,
    /// Draw character changes for visible replacement lines.
    pub inline_changes: bool,
    /// Show the change overview and allow jumping from it.
    pub overview: bool,
}

impl Default for TextPreferences {
    fn default() -> Self {
        Self {
            wrap: false,
            line_numbers: true,
            active_line: false,
            whitespace: false,
            align_changes: true,
            font_size: 13,
            tab_width: 4,
            syntax_highlight: true,
            inline_changes: true,
            overview: true,
        }
    }
}

/// Default rules used to compute comparisons.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ComparePreferences {
    /// Compare individual line terminators.
    pub strict_eol: bool,
    /// Ignore blank lines in two-way comparisons.
    pub ignore_blank: bool,
    /// Regular expressions whose matches are ignored when computing two-way differences.
    pub filters: Vec<String>,
}

/// Directory scan defaults and list presentation.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FolderPreferences {
    /// Compare entry names without case differences.
    pub ignore_case: bool,
    /// Exclude symbolic links from the scan.
    pub ignore_symlinks: bool,
    /// Compare metadata before reading file contents.
    pub shallow: bool,
    /// Time comparison resolution in milliseconds.
    pub time_resolution_ms: u64,
    /// Filename, directory name, or root-relative glob patterns to exclude.
    pub excludes: Vec<String>,
    /// Render dates in ISO format.
    pub iso_dates: bool,
    /// Display the permissions column.
    pub show_permissions: bool,
}

impl Default for FolderPreferences {
    fn default() -> Self {
        Self {
            ignore_case: false,
            ignore_symlinks: false,
            shallow: false,
            time_resolution_ms: 100,
            excludes: vec![],
            iso_dates: false,
            show_permissions: false,
        }
    }
}

/// Last valid normal window rectangle and whether the window was maximized.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPlacement {
    /// Horizontal position in platform logical pixels.
    pub x: f32,
    /// Vertical position in platform logical pixels.
    pub y: f32,
    /// Normal width in platform logical pixels.
    pub width: f32,
    /// Normal height in platform logical pixels.
    pub height: f32,
    /// Restore the window maximized while retaining its normal rectangle.
    pub maximized: bool,
}

impl WindowPlacement {
    /// Reject invalid sizes and positions before handing them to a window manager.
    pub fn is_valid(self) -> bool {
        (-65_536. ..=65_536.).contains(&self.x)
            && (-65_536. ..=65_536.).contains(&self.y)
            && (640. ..=16_384.).contains(&self.width)
            && (420. ..=16_384.).contains(&self.height)
    }
}

/// Type of a successfully opened comparison, independent of auto detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecentKind {
    /// Editable text pair.
    Text,
    /// Three-way text comparison.
    Merge,
    /// Two or three directories or archives.
    Folder,
    /// Two binary inputs.
    Hex,
    /// Two raster images.
    Image,
    /// Version-control working tree.
    Repository,
}

/// Recent input paths and optional labels. Launch-time write options are not recorded.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentComparison {
    /// Comparison type to reopen.
    pub kind: RecentKind,
    /// Re-detect the file format when reopening a text pair opened in Auto mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_detect: bool,
    /// Manual text decoders in pane order. Omitted when every pane uses detection.
    #[serde(
        default,
        deserialize_with = "read_recent_encodings",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub encodings: Vec<Option<String>>,
    /// Inputs in their original pane order.
    pub paths: Vec<PathBuf>,
    /// Optional display names in the same order.
    #[serde(default)]
    pub labels: Vec<String>,
}

fn read_recent_encodings<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Option<String>>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    // Decoder hints are optional. A malformed hint must not discard unrelated settings.
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl RecentComparison {
    fn normalize_encodings(&mut self) {
        if !matches!(self.kind, RecentKind::Text | RecentKind::Merge)
            || self.encodings.len() != self.paths.len()
        {
            self.encodings.clear();
            return;
        }
        for slot in &mut self.encodings {
            if let Some(label) = slot {
                let Some(choice) = crate::decoder_choice(label) else {
                    self.encodings.clear();
                    return;
                };
                *slot = choice;
            }
        }
        if self.encodings.iter().all(Option::is_none) {
            self.encodings.clear();
        }
    }

    fn is_valid(&self) -> bool {
        let count = self.paths.len();
        (match self.kind {
            RecentKind::Repository => count == 1,
            RecentKind::Merge => count == 3,
            RecentKind::Folder => matches!(count, 2 | 3),
            _ => count == 2,
        }) && self.paths.iter().all(|path| {
            path.is_absolute() && path.as_os_str().len() <= 32_768 && path.to_str().is_some()
        })
    }
}

/// Native settings and history stored separately from the WebView profile.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NativeSettings {
    /// Selected interface language.
    pub language: NativeLanguage,
    /// Selected interface theme.
    pub theme: NativeTheme,
    /// Text display preferences.
    pub text: TextPreferences,
    /// Comparison preferences.
    pub compare: ComparePreferences,
    /// Folder scan and display preferences.
    pub folder: FolderPreferences,
    /// Ordered most recently used comparison records.
    #[serde(deserialize_with = "read_recent_history")]
    pub recent: Vec<RecentComparison>,
    /// Last usable window placement.
    pub window: Option<WindowPlacement>,
}

fn read_recent_history<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<RecentComparison>, D::Error> {
    let serde_json::Value::Array(entries) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(Vec::new());
    };
    let mut history: Vec<RecentComparison> = Vec::new();
    for entry in entries
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .filter(RecentComparison::is_valid)
    {
        if history
            .iter()
            .any(|newer| newer.kind == entry.kind && newer.paths == entry.paths)
        {
            continue;
        }
        history.push(entry);
        if history.len() == RECENT_LIMIT {
            break;
        }
    }
    Ok(history)
}

impl NativeSettings {
    /// Insert or move the same ordered inputs to the front of recent history.
    pub fn remember(&mut self, mut entry: RecentComparison) {
        if !entry.is_valid() {
            return;
        }
        entry.normalize_encodings();
        self.recent
            .retain(|item| item.kind != entry.kind || item.paths != entry.paths);
        self.recent.insert(0, entry);
        self.recent.truncate(RECENT_LIMIT);
    }

    fn normalize(&mut self) {
        self.text.font_size = self.text.font_size.clamp(10, 28);
        if !matches!(self.text.tab_width, 2 | 4 | 8) {
            self.text.tab_width = 4;
        }
        self.window = self.window.filter(|bounds| bounds.is_valid());
        self.folder.time_resolution_ms = self.folder.time_resolution_ms.clamp(1, 86_400_000);
        self.recent.retain(RecentComparison::is_valid);
        self.recent.truncate(RECENT_LIMIT);
        for entry in &mut self.recent {
            entry.normalize_encodings();
            entry.labels.truncate(entry.paths.len());
            entry.labels.iter_mut().for_each(|label| {
                let mut end = label.len().min(1024);
                while !label.is_char_boundary(end) {
                    end -= 1;
                }
                label.truncate(end);
            });
        }
        fn limit_patterns(patterns: &mut Vec<String>) {
            let mut total = 0;
            patterns.retain(|pattern| {
                total += pattern.len();
                !pattern.is_empty() && total <= 8192
            });
            patterns.truncate(64);
        }
        limit_patterns(&mut self.compare.filters);
        limit_patterns(&mut self.folder.excludes);
    }
}

#[derive(Default)]
struct PublishState {
    seen: u64,
    written: u64,
}

/// Atomic settings writer. Generations protect against out-of-order jobs in one process.
pub struct SettingsFile {
    path: PathBuf,
    published: Mutex<PublishState>,
}

impl SettingsFile {
    /// Use a separate profile file (or a temporary file for tests).
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            published: Mutex::default(),
        }
    }

    /// Locate the platform config file without opening or creating it.
    pub fn user_profile() -> Option<Self> {
        dirs::config_dir().map(|path| {
            Self::new(
                path.join("CodeComparison")
                    .join("Native")
                    .join("settings.json"),
            )
        })
    }

    /// Settings file location.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Read a bounded JSON settings file, or return defaults for a new profile.
    pub fn read(&self) -> Result<NativeSettings, String> {
        let read = || -> Result<NativeSettings, String> {
            let file = match File::open(&self.path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Ok(NativeSettings::default());
                }
                Err(error) => return Err(error.to_string()),
            };
            let meta = file.metadata().map_err(|error| error.to_string())?;
            if !meta.is_file() || meta.len() > SETTINGS_LIMIT {
                return Err("not a settings file of at most 1 MiB".into());
            }
            let mut bytes = Vec::with_capacity(meta.len() as usize);
            file.take(SETTINGS_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string())?;
            if bytes.len() as u64 > SETTINGS_LIMIT {
                return Err("settings exceed 1 MiB".into());
            }
            let mut settings: NativeSettings =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            settings.normalize();
            Ok(settings)
        };
        read().map_err(|error| format!("{}: {error}", self.path.display()))
    }

    /// Atomically save only if `generation` is at least as recent as all previous attempts.
    pub fn write(&self, generation: u64, settings: &NativeSettings) -> Result<(), String> {
        let mut published = self
            .published
            .lock()
            .map_err(|_| "settings writer is unavailable")?;
        if generation < published.seen || generation <= published.written {
            return Ok(());
        }
        published.seen = generation;
        let write = || -> Result<(), String> {
            let mut settings = settings.clone();
            settings.normalize();
            let bytes = serde_json::to_vec_pretty(&settings).map_err(|error| error.to_string())?;
            if bytes.len() as u64 > SETTINGS_LIMIT {
                return Err("settings exceed 1 MiB".into());
            }
            if let Some(parent) = self
                .path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
            {
                fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            ccmp_io::save_atomic(&self.path, &bytes).map_err(|error| error.to_string())
        };
        write().map_err(|error| format!("{}: {error}", self.path.display()))?;
        published.written = generation;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_atomic_and_cannot_publish_an_older_background_generation() {
        let temp = tempfile::tempdir().unwrap();
        let file = SettingsFile::new(temp.path().join("profile/settings.json"));
        let mut settings = file.read().unwrap();
        assert!(settings.text.align_changes);
        settings.theme = NativeTheme::Dark;
        settings.text.font_size = 19;
        settings.text.align_changes = false;
        settings.text.syntax_highlight = false;
        settings.folder.excludes = vec![
            "**/build/**".into(),
            "*.{log,tmp}".into(),
            r"report\,1.txt".into(),
        ];
        let entry = RecentComparison {
            kind: RecentKind::Text,
            auto_detect: true,
            encodings: vec![None, Some("GB2312".into())],
            paths: vec![temp.path().join("左;边.rs"), temp.path().join("右边.rs")],
            labels: vec!["左".into(), "右".into()],
        };
        settings.remember(entry.clone());
        settings.remember(entry);
        assert_eq!(settings.recent.len(), 1);
        file.write(2, &settings).unwrap();
        file.write(1, &NativeSettings::default()).unwrap();
        assert_eq!(
            SettingsFile::new(file.path().to_owned()).read().unwrap(),
            settings
        );
    }

    #[test]
    fn duplicates_in_stored_history_keep_the_first_decoder_and_all_distinct_slots() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left", "right"].map(|name| temp.path().join(name));
        let pair = serde_json::json!({"kind":"text", "paths":paths, "encodings":["EUC-CN",null]});
        let mut entries = vec![pair];
        entries.extend(vec![
            serde_json::json!({"kind":"text", "paths":paths});
            RECENT_LIMIT
        ]);
        entries.push(serde_json::Value::Null);
        entries.push(serde_json::json!({"kind":"hex", "paths":paths}));
        for i in 0..RECENT_LIMIT {
            entries.push(serde_json::json!({"kind":"text", "paths":[paths[0], temp.path().join(i.to_string())]}));
        }
        let settings: NativeSettings =
            serde_json::from_value(serde_json::json!({"recent":entries})).unwrap();
        assert_eq!(settings.recent.len(), RECENT_LIMIT);
        assert_eq!(settings.recent[0].encodings, [Some("EUC-CN".into()), None]);
        assert_eq!(settings.recent[1].kind, RecentKind::Hex);
        assert_eq!(
            settings.recent.last().unwrap().paths[1],
            temp.path().join("7")
        );
    }

    #[test]
    fn recent_decoder_labels_round_trip_explicit_auto_alongside_manual_choices() {
        let temp = tempfile::tempdir().unwrap();
        let file = SettingsFile::new(temp.path().join("settings.json"));
        let paths = ["local", "result", "remote"].map(|name| temp.path().join(name));
        for (labels, expected) in [
            (
                ["auto", "gb2312", "utf-16be"],
                vec![None, Some("GB2312"), Some("UTF-16BE")],
            ),
            (["auto", "AUTO", "auto"], vec![]),
            (["auto", "unknown", "UTF-16BE"], vec![]),
        ] {
            let input = serde_json::json!({"recent": [{
                "kind":"merge", "paths":paths, "encodings":labels
            }]});
            fs::write(file.path(), serde_json::to_vec(&input).unwrap()).unwrap();
            let settings = file.read().unwrap();
            let [entry] = settings.recent.as_slice() else {
                panic!("missing recent merge")
            };
            assert_eq!(entry.paths, paths);
            assert_eq!(
                entry
                    .encodings
                    .iter()
                    .map(Option::as_deref)
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn corrupt_or_unbounded_profiles_do_not_change_existing_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("settings.json");
        let file = SettingsFile::new(path.clone());
        fs::write(&path, b"{invalid").unwrap();
        assert!(file.read().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{invalid");
        File::create(&path)
            .unwrap()
            .set_len(SETTINGS_LIMIT + 1)
            .unwrap();
        assert!(file.read().is_err());
    }
}
