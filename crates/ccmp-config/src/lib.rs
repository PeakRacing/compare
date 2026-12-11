//! Shared launch arguments and local Meld comparison files.
#![deny(missing_docs)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub mod native;

/// Whether this filename uses the Meld saved-comparison suffix.
pub fn is_saved_comparison(path: &Path) -> bool {
    ccmp_io::format_suffix(path).is_some_and(|ext| ext.eq_ignore_ascii_case("meldcmp"))
}

/// User-facing options shared by both interactive desktop launchers.
pub const DESKTOP_USAGE: &str = "\
Usage: Compare [OPTIONS] [PATH ...] [--diff [OPTIONS] PATH ...]

Open two files or directories to compare, three files to merge, or a repository.
  --diff                     Start another comparison group in a new tab
  -L, --label TEXT           Set the next pane label in the current group
  -a, --auto-compare         Open differing file pairs from a folder comparison
  --auto-merge               Apply automatic merging to a three-file comparison
  -o, --output PATH          Save the automatic merge result to PATH
  --comparison-file PATH     Open a saved .meldcmp comparison
  @blank                     Open a blank comparison
  --                         Treat remaining arguments as literal paths
  -h, --help                 Print this help and exit
  --version                  Print the application version and exit
";

/// Selectable text decoders in UI order. The first entry enables detection.
pub const TEXT_DECODERS: &[&str] = &[
    "auto",
    "UTF-8",
    "UTF-16LE",
    "UTF-16BE",
    "UTF-32LE",
    "UTF-32BE",
    "GB2312",
    "EUC-CN",
    "GB18030",
    "Big5",
    "Shift_JIS",
    "windows-1252",
];

/// One comparison requested on the command line.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchComparison {
    /// Paths to compare (one to three).
    pub paths: Vec<String>,
    /// Optional `-L` labels, positionally matching `paths`.
    pub labels: Vec<String>,
    /// Merge output path from `-o`/`--output`.
    pub output: Option<String>,
    /// Apply the auto-merge heuristic after opening.
    pub auto_merge: bool,
    /// Open every differing file automatically (`-a`).
    pub auto_compare: bool,
}

/// Parsed desktop launch request.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSpec {
    /// Comparisons requested with positional arguments or `--diff`.
    pub comparisons: Vec<LaunchComparison>,
    /// `@blank` opens an empty comparison tab.
    pub blank: bool,
    /// `--comparison-file` target.
    pub comparison_file: Option<String>,
}

impl LaunchSpec {
    /// Resolve paths relative to the process that issued the launch request.
    pub fn resolve_relative_to(&mut self, cwd: &Path) {
        let resolve = |path: &mut String| {
            let input = Path::new(path);
            if !input.is_absolute() {
                #[cfg(windows)]
                let input = {
                    use std::path::{Component, Prefix};
                    let mut components = input.components();
                    match (components.next(), cwd.components().next()) {
                        (Some(Component::Prefix(arg)), Some(Component::Prefix(base)))
                            if matches!((arg.kind(), base.kind()),
                                (Prefix::Disk(a), Prefix::Disk(b) | Prefix::VerbatimDisk(b)) if a == b) =>
                        {
                            // F:name and F: refer to the sending directory on F:.
                            // Joining the prefixed path directly would discard cwd.
                            let tail = components.as_path();
                            if matches!(tail.components().next(), Some(Component::Prefix(_))) {
                                // Never reinterpret a second drive prefix as the destination.
                                input
                            } else {
                                tail
                            }
                        }
                        _ => input,
                    }
                };
                let resolved = if input.as_os_str().is_empty() {
                    cwd.to_owned()
                } else {
                    cwd.join(input)
                };
                *path = resolved.to_string_lossy().into_owned();
            }
        };
        for group in &mut self.comparisons {
            group.paths.iter_mut().for_each(resolve);
            group.output.iter_mut().for_each(resolve);
        }
        self.comparison_file.iter_mut().for_each(resolve);
    }
}

fn flush_comparison(spec: &mut LaunchSpec, current: &mut LaunchComparison) {
    if current.paths.is_empty() {
        return;
    }
    spec.comparisons.push(std::mem::take(current));
}

/// A comparison loaded from a Meld `.meldcmp` file.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedComparison {
    /// Comparison type as stored by Meld (`File`, `Folder`, `Version control`, `Merge`).
    pub kind: String,
    /// Resolved local paths listed in creation order.
    pub paths: Vec<String>,
    /// Optional CodeComparison view hint. Other readers still see a File comparison.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_view: Option<SavedFileView>,
    /// Explicit decoders in file order. Empty for automatic detection and legacy files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub encodings: Vec<Option<String>>,
    /// Optional text pane titles, in file order. Empty entries use the file name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
/// A file view that CodeComparison can restore on reopen.
pub enum SavedFileView {
    /// Force text decoding.
    Text,
    /// Show the original bytes.
    Hex,
    /// Compare images.
    Image,
}

fn decode_percent(value: &str) -> Result<String, String> {
    let mut bytes = value.bytes();
    let mut out = Vec::with_capacity(value.len());
    let hex = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let high = bytes
                .next()
                .and_then(hex)
                .ok_or("invalid comparison URI escape")?;
            let low = bytes
                .next()
                .and_then(hex)
                .ok_or("invalid comparison URI escape")?;
            high << 4 | low
        } else {
            byte
        };
        if byte == 0 {
            return Err("comparison URI contains a NUL byte".into());
        }
        out.push(byte);
    }
    String::from_utf8(out).map_err(|_| "comparison URI is not UTF-8".into())
}

fn file_uri_to_path(uri: &str) -> Result<PathBuf, String> {
    let (_, path) = uri
        .trim()
        .split_once(':')
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("file"))
        .ok_or_else(|| format!("unsupported comparison URI: {uri}"))?;
    let rest = if let Some(authority_and_path) = path.strip_prefix("//") {
        let boundary = authority_and_path
            .find('/')
            .unwrap_or(authority_and_path.len());
        let (authority, path) = authority_and_path.split_at(boundary);
        if !authority.is_empty() && !authority.eq_ignore_ascii_case("localhost") {
            return Err(format!("unsupported comparison URI authority: {uri}"));
        }
        path
    } else {
        path
    };
    if !rest.starts_with('/') {
        return Err("comparison URI has no path".into());
    }
    let decoded = decode_percent(rest)?;
    // Older Windows exports stored the Win32 namespace prefix in the URI.
    // Verbatim paths require native separators, otherwise Win32 can trim a
    // trailing dot or space and open a different file.
    #[cfg(windows)]
    if let Some(tail) = decoded.strip_prefix("//?/") {
        let path = PathBuf::from(format!(r"\\?\{}", tail.replace('/', r"\")));
        use std::path::{Component, Prefix};
        if matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)))
        {
            return Ok(path);
        }
    }
    #[cfg(windows)]
    let decoded = if decoded.as_bytes().get(2) == Some(&b':')
        && decoded
            .as_bytes()
            .get(1)
            .is_some_and(u8::is_ascii_alphabetic)
    {
        if decoded.as_bytes().get(3) != Some(&b'/') {
            return Err("comparison URI needs an absolute drive path".into());
        }
        decoded[1..].to_owned()
    } else {
        decoded
    };
    Ok(PathBuf::from(decoded))
}

#[cfg(windows)]
fn windows_uri_path(absolute: &str) -> String {
    ccmp_io::ordinary_windows_path(absolute)
        .as_deref()
        .unwrap_or(absolute)
        .replace('\\', "/")
}

/// Read a Meld comparison section from INI text.
pub fn parse_saved_comparison(text: &str) -> Result<SavedComparison, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut section = false;
    let mut kind = None;
    let mut uris: Option<String> = None;
    let mut uri_indent = None;
    let mut file_view = None;
    let mut decoder_hint = None;
    let mut label_hint = None;
    // Empty records are ignored below, including the gap between CR and LF.
    for raw in text.split(['\r', '\n']) {
        let line = raw.trim();
        if section && let Some(value) = line.strip_prefix("# codecomparison-labels:") {
            label_hint = Some(value);
            continue;
        }
        if section && let Some(value) = line.strip_prefix("# codecomparison-decoders:") {
            decoder_hint = Some(value);
            continue;
        }
        if section && let Some(value) = line.strip_prefix("# codecomparison-file-view:") {
            file_view = match value.trim() {
                "text" => Some(SavedFileView::Text),
                "hex" => Some(SavedFileView::Hex),
                "image" => Some(SavedFileView::Image),
                _ => None,
            };
            continue;
        }
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            uri_indent = None;
            section = line.eq_ignore_ascii_case("[Comparison]");
            continue;
        }
        if !section {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if uri_indent.is_some_and(|start| indent > start)
            && let Some(list) = &mut uris
        {
            list.push('\n');
            list.push_str(line);
            continue;
        }
        uri_indent = None;
        let Some((key, value)) = line.split_once(['=', ':']) else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "type" => kind = Some(value.trim().to_owned()),
            "uris" => {
                uris = Some(value.trim().to_owned());
                uri_indent = Some(indent);
            }
            _ => {}
        }
    }
    let kind = kind.ok_or("comparison file has no Comparison/type")?;
    let uris = uris.ok_or("comparison file has no Comparison/uris")?;
    let paths = uris
        .trim()
        .split_terminator(';')
        .map(str::trim)
        .map(|uri| {
            if uri.is_empty() || uri.contains(['\n', '\r']) {
                return Err("comparison file has an empty or incomplete URI".into());
            }
            file_uri_to_path(uri)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if paths.is_empty() {
        return Err("comparison file lists no paths".to_owned());
    }
    let encodings = decoder_hint
        .filter(|_| supports_decoders(&kind, paths.len(), file_view))
        .and_then(|hint| {
            let labels = hint.trim().split(';').map(str::trim);
            let choices = labels.map(decoder_choice).collect::<Option<Vec<_>>>()?;
            (choices.len() == paths.len()).then_some(choices)
        })
        .unwrap_or_default();
    Ok(SavedComparison {
        labels: label_hint
            .filter(|_| supports_decoders(&kind, paths.len(), file_view))
            .and_then(|value| serde_json::from_str::<Vec<String>>(value).ok())
            .filter(|labels| labels.len() == paths.len())
            .unwrap_or_default(),
        encodings,
        file_view: if kind.eq_ignore_ascii_case("file") && paths.len() == 2 {
            file_view
        } else {
            None
        },
        kind,
        paths: paths
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    })
}

fn path_to_file_uri(path: &str) -> Result<String, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("comparison input has an empty path or a NUL byte".into());
    }
    // A file URI has an absolute path. Adding a slash to a relative input
    // would silently point the saved comparison at the root of the drive.
    let absolute = std::path::absolute(path)
        .map_err(|error| format!("cannot resolve comparison input {path}: {error}"))?;
    let absolute = absolute
        .to_str()
        .ok_or("comparison input path is not UTF-8")?;
    #[cfg(windows)]
    let absolute = windows_uri_path(absolute);
    let mut encoded = String::new();
    if !absolute.starts_with('/') {
        encoded.push('/');
    }
    for character in absolute.chars() {
        if character.is_ascii_alphanumeric()
            || matches!(character, '-' | '_' | '.' | '~' | '/' | ':')
        {
            encoded.push(character);
        } else {
            let mut buffer = [0u8; 4];
            for byte in character.encode_utf8(&mut buffer).as_bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Ok(format!("file://{encoded}"))
}

/// Encode a Meld comparison so callers can use their own checked writer.
pub fn format_saved_comparison(kind: &str, paths: &[String]) -> Result<String, String> {
    format_saved_comparison_with_view(kind, paths, None)
}

/// Encode a Meld comparison with an optional view hint stored in a comment.
pub fn format_saved_comparison_with_view(
    kind: &str,
    paths: &[String],
    view: Option<SavedFileView>,
) -> Result<String, String> {
    format_saved_comparison_with_decoders(kind, paths, view, &[])
}

fn supports_decoders(kind: &str, count: usize, view: Option<SavedFileView>) -> bool {
    (kind.eq_ignore_ascii_case("file")
        && count == 2
        && matches!(view, None | Some(SavedFileView::Text)))
        || (kind.eq_ignore_ascii_case("merge") && count == 3 && view.is_none())
}

// Unknown labels invalidate the optional extension, so older readers can still open the paths.
fn decoder_choice(label: &str) -> Option<Option<String>> {
    TEXT_DECODERS
        .iter()
        .find(|item| item.eq_ignore_ascii_case(label))
        .map(|&item| (item != "auto").then(|| item.to_owned()))
}

/// Encode explicit pane decoders as an optional Meld-compatible comment.
pub fn format_saved_comparison_with_decoders(
    kind: &str,
    paths: &[String],
    view: Option<SavedFileView>,
    encodings: &[Option<String>],
) -> Result<String, String> {
    format_saved_text_comparison(kind, paths, view, encodings, &[])
}

/// Format a Meld comparison with optional CodeComparison text pane settings.
pub fn format_saved_text_comparison(
    kind: &str,
    paths: &[String],
    view: Option<SavedFileView>,
    encodings: &[Option<String>],
    labels: &[String],
) -> Result<String, String> {
    if paths.is_empty() {
        return Err("a comparison needs at least one path".into());
    }
    if kind.trim().is_empty() || kind.contains(['\r', '\n']) {
        return Err("invalid comparison type".into());
    }
    // Meld reads this value as a case-sensitive enum, even though our
    // reader accepts comparison files from older builds.
    let kind = ["File", "Folder", "Version control", "Merge"]
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(kind))
        .unwrap_or(kind);
    let hint = match view {
        Some(SavedFileView::Text) => "# codecomparison-file-view: text\n",
        Some(SavedFileView::Hex) => "# codecomparison-file-view: hex\n",
        Some(SavedFileView::Image) => "# codecomparison-file-view: image\n",
        None => "",
    };
    if view.is_some() && (!kind.eq_ignore_ascii_case("file") || paths.len() != 2) {
        return Err("a file view requires exactly two file paths".into());
    }
    check_comparison_size(kind.len())?;
    let mut text = format!("[Comparison]\ntype = {kind}\nuris = ");
    for (index, path) in paths.iter().enumerate() {
        let uri = path_to_file_uri(path)?;
        let separator = usize::from(index != 0);
        check_comparison_size(text.len() + separator + uri.len() + 1 + hint.len())?;
        if index != 0 {
            text.push(';');
        }
        text.push_str(&uri);
    }
    text.push('\n');
    text.push_str(hint);
    if !encodings.is_empty() {
        if !supports_decoders(kind, paths.len(), view) || encodings.len() != paths.len() {
            return Err("decoder choices must match the text comparison inputs".into());
        }
        let choices = encodings
            .iter()
            .map(|label| decoder_choice(label.as_deref().unwrap_or("auto")))
            .collect::<Option<Vec<_>>>()
            .ok_or("unsupported saved decoder")?;
        if choices.iter().any(Option::is_some) {
            let labels: Vec<_> = choices
                .iter()
                .map(|choice| choice.as_deref().unwrap_or("auto"))
                .collect();
            text.push_str(&format!(
                "# codecomparison-decoders: {}\n",
                labels.join(";")
            ));
        }
    }
    if labels.iter().any(|label| !label.is_empty()) {
        if !supports_decoders(kind, paths.len(), view) || labels.len() != paths.len() {
            return Err("pane labels must match the text comparison inputs".into());
        }
        text.push_str("# codecomparison-labels: ");
        text.push_str(&serde_json::to_string(labels).map_err(|error| error.to_string())?);
        text.push('\n');
    }
    check_comparison_size(text.len())?;
    Ok(text)
}

const MAX_COMPARISON_BYTES: usize = 1024 * 1024;

fn check_comparison_size(bytes: usize) -> Result<(), String> {
    if bytes > MAX_COMPARISON_BYTES {
        return Err("comparison file exceeds 1 MiB".into());
    }
    Ok(())
}

/// Write a Meld comparison file atomically to a user-selected destination.
pub fn write_saved_comparison(path: &Path, kind: &str, paths: &[String]) -> Result<(), String> {
    write_saved_comparison_with_view(path, kind, paths, None)
}

/// Atomically write a Meld comparison with an optional CodeComparison view hint.
pub fn write_saved_comparison_with_view(
    path: &Path,
    kind: &str,
    paths: &[String],
    view: Option<SavedFileView>,
) -> Result<(), String> {
    let text = format_saved_comparison_with_view(kind, paths, view)?;
    ccmp_io::save_atomic(path, text.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Read a local comparison file. Limit reads so a mistaken selection does
/// not allocate an arbitrary file on the UI worker.
pub fn read_saved_comparison(path: &Path) -> Result<SavedComparison, String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !file
        .metadata()
        .map_err(|error| error.to_string())?
        .is_file()
    {
        return Err("comparison file must be a regular file".into());
    }
    let mut text = String::new();
    file.take(MAX_COMPARISON_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    check_comparison_size(text.len())?;
    parse_saved_comparison(&text)
}

/// Reject unrepresentable arguments before resolving paths or forwarding a launch.
pub fn build_os_launch_spec(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<LaunchSpec, String> {
    let args = args
        .into_iter()
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "A launch argument contains invalid Unicode".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (spec, error) = parse_launch_args(args);
    match error {
        Some(message) => Err(message),
        None => Ok(spec),
    }
}

/// Parse Meld-compatible launch arguments, skipping the flags `tauri dev`
/// appends through cargo (`--no-default-features --color always --`).
pub fn build_launch_spec<I>(args: I) -> LaunchSpec
where
    I: IntoIterator<Item = String>,
{
    parse_launch_args(args).0
}

fn parse_launch_args(args: impl IntoIterator<Item = String>) -> (LaunchSpec, Option<String>) {
    let mut spec = LaunchSpec::default();
    let mut error = None;
    let mut current = LaunchComparison::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--" {
            current.paths.extend(iter.take(3 - current.paths.len()));
            break;
        }
        let (option, attached) = if arg.starts_with("--") {
            arg.split_once('=')
                .filter(|(name, _)| {
                    matches!(
                        *name,
                        "--color" | "--label" | "--output" | "--comparison-file"
                    )
                })
                .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)))
        } else if let Some((name @ ("-L" | "-o"), tail)) = arg.split_at_checked(2)
            && !tail.is_empty()
        {
            (name, Some(tail.strip_prefix('=').unwrap_or(tail)))
        } else {
            (arg.as_str(), None)
        };
        let mut value = || {
            let value = attached.map(str::to_owned).or_else(|| iter.next());
            if value.is_none()
                || (matches!(option, "-o" | "--output" | "--comparison-file")
                    && value.as_deref() == Some(""))
            {
                error.get_or_insert_with(|| format!("{option} requires a value"));
            }
            value
        };
        match option {
            "--color" => {
                // `--color VALUE`; the value is never a comparison path.
                value();
            }
            "--no-default-features" => {}
            "-L" | "--label" => {
                if let Some(label) = value() {
                    current.labels.push(label);
                }
            }
            "-o" | "--output" => current.output = value(),
            "-a" | "--auto-compare" => current.auto_compare = true,
            "--auto-merge" => current.auto_merge = true,
            "-n" | "--newtab" | "-u" | "--unified" => {}
            "--comparison-file" => spec.comparison_file = value(),
            "--diff" => flush_comparison(&mut spec, &mut current),
            "@blank" => spec.blank = true,
            _ if arg.starts_with('-') => {}
            _ => {
                if current.paths.len() < 3 {
                    current.paths.push(arg);
                }
            }
        }
    }
    flush_comparison(&mut spec, &mut current);
    (spec, error)
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_launch_validates_option_values_but_preserves_literals_and_empty_labels() {
        let launch =
            |args: &[&str]| super::build_os_launch_spec(args.iter().map(std::ffi::OsString::from));
        for option in ["-o", "--output", "--comparison-file", "--label", "-L"] {
            assert_eq!(
                launch(&["a", "b", option]).unwrap_err(),
                format!("{option} requires a value")
            );
        }
        let spec = launch(&["--label=", "-o", "-output", "--", "-L", "--comparison-file"]).unwrap();
        let group = &spec.comparisons[0];
        assert_eq!(group.paths, ["-L", "--comparison-file"]);
        assert_eq!(group.labels, [""]);
        assert_eq!(group.output.as_deref(), Some("-output"));
    }

    #[cfg(windows)]
    #[test]
    fn saved_drive_uri_cannot_resolve_relative_to_the_drive_working_directory() {
        for uri in ["file:///C:", "file:///C:other.txt", "file:///C%3Aother.txt"] {
            let ini = format!("[Comparison]\ntype = File\nuris = file:///C:/first;{uri}\n");
            assert!(super::parse_saved_comparison(&ini).is_err(), "{uri}");
        }
        assert!(
            super::file_uri_to_path("file:///C:/")
                .unwrap()
                .is_absolute()
        );
        assert!(
            super::file_uri_to_path("file:///C:/other.txt")
                .unwrap()
                .is_absolute()
        );
    }
    #[cfg(windows)]
    #[test]
    fn invalid_launch_path_cannot_alias_a_replacement_character() {
        use std::os::windows::ffi::OsStringExt;
        let invalid = std::ffi::OsString::from_wide(&[0xd800]);
        assert!(super::build_os_launch_spec([invalid]).is_err());
        assert!(super::build_os_launch_spec(["�".into()]).is_ok());
    }
    use super::*;

    #[test]
    fn oversized_export_preserves_an_existing_comparison() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("existing.meldcmp");
        let paths = ["left", "right"].map(str::to_owned);
        write_saved_comparison(&session, "File", &paths).unwrap();
        let saved = std::fs::read(&session).unwrap();
        let oversized = vec!["中文".repeat(100); 1024];
        assert_eq!(
            write_saved_comparison(&session, "Folder", &oversized).unwrap_err(),
            "comparison file exceeds 1 MiB"
        );
        assert_eq!(std::fs::read(&session).unwrap(), saved);
        assert!(read_saved_comparison(&session).is_ok());
    }

    #[test]
    fn encoded_session_at_the_byte_limit_reopens_and_one_extra_byte_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("boundary.meldcmp");
        let path = dir.path().join("中文 #%.txt").to_str().unwrap().to_owned();
        let first = format_saved_comparison("Folder", std::slice::from_ref(&path)).unwrap();
        let stride = path_to_file_uri(&path).unwrap().len() + 1;
        let remaining = MAX_COMPARISON_BYTES - first.len();
        let mut paths = vec![path; 1 + remaining / stride];
        paths
            .last_mut()
            .unwrap()
            .push_str(&"x".repeat(remaining % stride));
        write_saved_comparison(&session, "Folder", &paths).unwrap();
        let bytes = std::fs::read(&session).unwrap();
        assert_eq!(bytes.len(), MAX_COMPARISON_BYTES);
        let restored = read_saved_comparison(&session).unwrap();
        assert_eq!(restored.paths.len(), paths.len());
        assert_eq!(
            Path::new(restored.paths.last().unwrap()),
            Path::new(paths.last().unwrap())
        );
        paths.last_mut().unwrap().push('x');
        assert_eq!(
            write_saved_comparison(&session, "Folder", &paths).unwrap_err(),
            "comparison file exceeds 1 MiB"
        );
        assert_eq!(std::fs::read(session).unwrap(), bytes);
    }

    fn parse(args: &[&str]) -> LaunchSpec {
        build_launch_spec(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn saved_comparison_import_accepts_cr_only_and_mixed_record_endings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("中文.meldcmp");
        for continuation in ["\r", "\n", "\r\n"] {
            let ini = format!(
                concat!(
                    "\u{feff}[Comparison]\rtype = File\r",
                    "uris = file:///samples/a;{}    file:///samples/b\r",
                    "# codecomparison-file-view: text\r",
                    "# codecomparison-decoders: GB2312;UTF-8\r",
                    "# codecomparison-labels: [\"左\",\"右\"]"
                ),
                continuation
            );
            std::fs::write(&path, ini).unwrap();
            let saved = read_saved_comparison(&path).unwrap();
            assert_eq!(saved.paths, ["/samples/a", "/samples/b"]);
            assert_eq!(saved.file_view, Some(SavedFileView::Text));
            assert_eq!(
                saved.encodings,
                [Some("GB2312".into()), Some("UTF-8".into())]
            );
            assert_eq!(saved.labels, ["左", "右"]);
        }
    }

    #[test]
    fn saved_merge_with_ini_colon_delimiters_restores_order_and_metadata() {
        let session = concat!(
            "[Comparison]\r\n",
            "type: Merge\r\n",
            "uris: file:///samples/local=a.txt;\r\n",
            "    file:///samples/result%20b.txt;\r\n",
            "    file:///samples/remote=c.txt\r\n",
            "# codecomparison-decoders: GB2312;auto;UTF-16LE\r\n",
            "# codecomparison-labels: [\"本地=a\",\"结果:b\",\"远端\"]\r\n",
        );
        let saved = parse_saved_comparison(session).unwrap();
        assert_eq!(saved.kind, "Merge");
        let names: Vec<_> = saved
            .paths
            .iter()
            .map(|path| Path::new(path).file_name().unwrap())
            .collect();
        assert_eq!(names, ["local=a.txt", "result b.txt", "remote=c.txt"]);
        assert_eq!(
            saved.encodings,
            [Some("GB2312".into()), None, Some("UTF-16LE".into())]
        );
        assert_eq!(saved.labels, ["本地=a", "结果:b", "远端"]);
    }

    #[test]
    fn saved_file_uri_spellings_restore_decoders_and_preserve_the_path() {
        let left = file_uri_to_path("file:///Test/Case%20A").unwrap();
        let right = file_uri_to_path("file:///Test/Case%20B").unwrap();
        for prefix in ["FILE:", "FiLe://", "file://LOCALHOST"] {
            let session = format!(
                "[Comparison]\ntype = File\nuris = {prefix}/Test/Case%20A;{prefix}/Test/Case%20B\n# codecomparison-file-view: text\n# codecomparison-decoders: GB2312;auto\n"
            );
            let saved = parse_saved_comparison(&session).unwrap();
            assert_eq!(
                saved.paths.iter().map(Path::new).collect::<Vec<_>>(),
                [left.as_path(), right.as_path()]
            );
            assert_eq!(saved.file_view, Some(SavedFileView::Text));
            assert_eq!(saved.encodings, [Some("GB2312".into()), None]);
        }
        for invalid in [
            "FILE:relative",
            "FILE://remote/share",
            "FiLe://localhost",
            "https:///Test",
        ] {
            assert!(file_uri_to_path(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn session_decoder_hints_are_optional_and_scoped_to_text_panes() {
        let paths = ["left", "right"].map(str::to_owned);
        let base =
            format_saved_comparison_with_view("File", &paths, Some(SavedFileView::Text)).unwrap();
        let write = |choices: &[Option<String>]| {
            format_saved_comparison_with_decoders(
                "File",
                &paths,
                Some(SavedFileView::Text),
                choices,
            )
        };
        assert_eq!(write(&[None, None]).unwrap(), base);
        let choices = [Some("EUC-CN".to_owned()), Some("GB2312".to_owned())];
        assert_eq!(
            parse_saved_comparison(&write(&choices).unwrap())
                .unwrap()
                .encodings,
            choices
        );
        assert!(write(&[None, Some("UTF-8\n[Comparison]".into())]).is_err());
        for (kind, view, hint) in [
            ("File", "text", "GB2312"),
            ("File", "text", "future;auto"),
            ("File", "hex", "UTF-8;auto"),
            ("Folder", "text", "UTF-8;auto"),
        ] {
            let text = format!(
                "[Comparison]\ntype = {kind}\nuris = file:///left;file:///right\n# codecomparison-file-view: {view}\n# codecomparison-decoders: {hint}\n"
            );
            let parsed = parse_saved_comparison(&text).unwrap();
            assert!(parsed.encodings.is_empty());
            assert_eq!(parsed.paths.len(), 2);
        }
    }

    #[test]
    fn pane_titles_round_trip_without_leaking_into_other_ini_fields() {
        let paths = ["left", "result", "right"].map(str::to_owned);
        let labels = ["本地;\"甲\"\n[Comparison]", "", "远端\\🧪"].map(str::to_owned);
        let text = format_saved_text_comparison("Merge", &paths, None, &[], &labels).unwrap();
        assert_eq!(parse_saved_comparison(&text).unwrap().labels, labels);
        assert_eq!(
            text.lines().filter(|line| *line == "[Comparison]").count(),
            1
        );
        let legacy = format_saved_comparison_with_decoders("File", &paths[..2], None, &[]).unwrap();
        for invalid in ["not-json", "[\"only one\"]", "[1,2]"] {
            let session = format!("{legacy}# codecomparison-labels: {invalid}\n");
            assert!(parse_saved_comparison(&session).unwrap().labels.is_empty());
        }
        assert!(format_saved_text_comparison("Folder", &paths, None, &[], &labels).is_err());
    }

    #[test]
    fn parses_pair_with_labels_and_output() {
        let spec = parse(&[
            "-L",
            "Left",
            "a.txt",
            "-L",
            "Right",
            "b.txt",
            "-o",
            "out.txt",
            "--auto-merge",
        ]);
        assert_eq!(spec.comparisons.len(), 1);
        let group = &spec.comparisons[0];
        assert_eq!(group.paths, ["a.txt", "b.txt"]);
        assert_eq!(group.labels, ["Left", "Right"]);
        assert_eq!(group.output.as_deref(), Some("out.txt"));
        assert!(group.auto_merge);
    }

    #[test]
    fn compact_short_values_stay_with_their_group_and_allow_literal_filenames() {
        let spec = parse(&[
            "-L左=一",
            "left",
            "-L=右侧",
            "right",
            "--diff",
            "-o合并 输出.txt",
            "--auto-merge",
            "--",
            "-Lliteral",
            "-out",
            "@blank",
        ]);
        let [pair, merge] = spec.comparisons.as_slice() else {
            panic!("expected two groups")
        };
        assert_eq!(pair.paths, ["left", "right"]);
        assert_eq!(pair.labels, ["左=一", "右侧"]);
        assert!(pair.output.is_none());
        assert_eq!(merge.paths, ["-Lliteral", "-out", "@blank"]);
        assert!(merge.auto_merge && !spec.blank && merge.labels.is_empty());
        assert_eq!(merge.output.as_deref(), Some("合并 输出.txt"));
        assert_eq!(
            parse(&["-o==result", "a"]).comparisons[0].output.as_deref(),
            Some("=result")
        );
    }

    #[test]
    fn splits_diff_groups() {
        let spec = parse(&["--diff", "a", "b", "--diff", "c", "d", "e"]);
        assert_eq!(spec.comparisons.len(), 2);
        assert_eq!(spec.comparisons[0].paths, ["a", "b"]);
        assert_eq!(spec.comparisons[1].paths, ["c", "d", "e"]);
    }

    #[test]
    fn relaunch_resolves_paths_and_output_in_the_callers_working_directory() {
        let cwd = std::env::temp_dir().join("caller");
        let mut spec = parse(&[
            "a.txt",
            "b.txt",
            "-o",
            "out.txt",
            "--comparison-file",
            "saved.meldcmp",
        ]);
        spec.resolve_relative_to(&cwd);
        assert_eq!(
            spec.comparisons[0].paths,
            ["a.txt", "b.txt"].map(|p| cwd.join(p).to_string_lossy().into_owned())
        );
        assert_eq!(
            spec.comparisons[0].output.as_deref(),
            cwd.join("out.txt").to_str()
        );
        assert_eq!(
            spec.comparison_file.as_deref(),
            cwd.join("saved.meldcmp").to_str()
        );
    }

    #[cfg(windows)]
    #[test]
    fn relaunch_resolves_same_drive_relative_arguments_before_forwarding() {
        let mut spec = parse(&[
            "f:左.txt",
            "F:",
            "-o",
            r"F:out\result",
            "--comparison-file",
            "f:tabs.meldcmp",
        ]);
        let cwd = std::path::Path::new(r"F:\caller\sub");
        spec.resolve_relative_to(cwd);
        assert_eq!(
            spec.comparisons[0].paths,
            [r"F:\caller\sub\左.txt", r"F:\caller\sub"]
        );
        assert_eq!(
            spec.comparisons[0].output.as_deref(),
            Some(r"F:\caller\sub\out\result")
        );
        assert_eq!(
            spec.comparison_file.as_deref(),
            Some(r"F:\caller\sub\tabs.meldcmp")
        );
    }

    #[test]
    fn skips_cargo_artifacts() {
        let spec = parse(&["a", "b", "--no-default-features", "--color", "always", "--"]);
        assert_eq!(spec.comparisons.len(), 1);
        assert_eq!(spec.comparisons[0].paths, ["a", "b"]);
    }

    #[test]
    fn literal_file_names_and_attached_values_survive_grouping() {
        let spec = parse(&[
            "--color=always",
            "--label=左=一",
            "--auto-merge",
            "--output=结果=1",
            "--diff",
            "always",
            "middle",
            "remote",
            "--diff",
            "--",
            "--diff",
            "@blank",
            "-L",
        ]);
        assert_eq!(spec.comparisons.len(), 2);
        let first = &spec.comparisons[0];
        assert_eq!(first.paths, ["always", "middle", "remote"]);
        assert_eq!(first.labels, ["左=一"]);
        assert_eq!(first.output.as_deref(), Some("结果=1"));
        assert!(first.auto_merge);
        let second = &spec.comparisons[1];
        assert_eq!(second.paths, ["--diff", "@blank", "-L"]);
        assert!(!second.auto_merge && second.output.is_none() && !spec.blank);
        assert_eq!(
            parse(&["--comparison-file=a=b.meldcmp"])
                .comparison_file
                .as_deref(),
            Some("a=b.meldcmp")
        );
    }

    #[test]
    fn blank_and_comparison_file() {
        let spec = parse(&["@blank", "--comparison-file", "one.meldcmp"]);
        assert!(spec.blank);
        assert_eq!(spec.comparison_file.as_deref(), Some("one.meldcmp"));
        assert!(spec.comparisons.is_empty());
    }

    #[test]
    fn parses_meld_comparison_file() {
        let text =
            "[Comparison]\ntype = File\nuris = file:///C:/work/a%20b.txt;file:///C:/work/c.txt\n";
        let saved = parse_saved_comparison(text).expect("parse");
        assert_eq!(saved.kind, "File");
        #[cfg(windows)]
        assert_eq!(saved.paths, vec!["C:/work/a b.txt", "C:/work/c.txt"]);
        #[cfg(not(windows))]
        assert_eq!(saved.paths, vec!["/C:/work/a b.txt", "/C:/work/c.txt"]);
    }

    #[test]
    fn meld_repository_export_uses_the_canonical_type_and_accepts_legacy_bom_files() {
        let export = format_saved_comparison("Version Control", &["C:/工作区/a;b".into()]).unwrap();
        assert!(export.contains("\ntype = Version control\n"));
        assert!(export.contains("a%3Bb"));
        let old = format!(
            "\u{feff}{}",
            export.replace("Version control", "Version Control")
        );
        let legacy = parse_saved_comparison(&old).unwrap();
        let current = parse_saved_comparison(&export).unwrap();
        assert_eq!(legacy.kind, "Version Control");
        assert_eq!(legacy.paths, current.paths);
        assert!(current.paths[0].ends_with("/工作区/a;b"));
    }

    #[test]
    fn writes_comparison_uris_that_parse_back() {
        let path = if cfg!(windows) {
            "C:\\work\\a b.txt"
        } else {
            "/C:/work/a b.txt"
        };
        let uri = path_to_file_uri(path).unwrap();
        assert_eq!(uri, "file:///C:/work/a%20b.txt");
        let text = format!("[Comparison]\ntype = File\nuris = {uri};file:///C:/work/c.txt\n");
        let saved = parse_saved_comparison(&text).expect("parse");
        #[cfg(windows)]
        assert_eq!(saved.paths, vec!["C:/work/a b.txt", "C:/work/c.txt"]);
        #[cfg(not(windows))]
        assert_eq!(saved.paths, vec!["/C:/work/a b.txt", "/C:/work/c.txt"]);
    }

    #[test]
    fn exporting_a_relative_input_reopens_the_file_from_the_launch_directory() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let relative = Path::new(dir.path().file_name().unwrap()).join("相对 ;#%.txt");
        let absolute = dir.path().join("另一侧.txt");
        std::fs::write(&relative, b"left").unwrap();
        std::fs::write(&absolute, b"right").unwrap();
        let session = dir.path().join("example.meldcmp");
        write_saved_comparison(
            &session,
            "File",
            &[
                relative.to_str().unwrap().into(),
                absolute.to_str().unwrap().into(),
            ],
        )
        .unwrap();
        let reopened = read_saved_comparison(&session).unwrap();
        assert_eq!(
            Path::new(&reopened.paths[0]),
            std::path::absolute(relative).unwrap()
        );
        assert_eq!(Path::new(&reopened.paths[1]), absolute);
        assert_eq!(std::fs::read(&reopened.paths[0]).unwrap(), b"left");
        assert_eq!(std::fs::read(&reopened.paths[1]).unwrap(), b"right");
    }

    #[cfg(windows)]
    #[test]
    fn exporting_a_drive_relative_input_freezes_its_resolved_path() {
        use std::path::{Component, Prefix};
        let cwd = std::env::current_dir().unwrap();
        let Some(Component::Prefix(prefix)) = cwd.components().next() else {
            return;
        };
        let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
            return;
        };
        let fixture = tempfile::tempdir_in(&cwd).unwrap();
        let file = fixture.path().join("有空格 #%.txt");
        std::fs::write(&file, b"drive-relative").unwrap();
        let relative = format!(
            "{}:{}",
            char::from(drive),
            file.strip_prefix(&cwd).unwrap().display()
        );
        let uri = path_to_file_uri(&relative).unwrap();
        assert!(uri.starts_with(&format!("file:///{}:/", char::from(drive))));
        let restored = file_uri_to_path(&uri).unwrap();
        assert!(restored.is_absolute());
        assert_eq!(
            std::fs::canonicalize(&restored).unwrap(),
            std::fs::canonicalize(file).unwrap()
        );
        assert_eq!(std::fs::read(restored).unwrap(), b"drive-relative");
    }

    #[test]
    #[cfg(unix)]
    fn unix_filename_backslashes_remain_part_of_the_filename() {
        let path = "/project/left\\side";
        let uri = path_to_file_uri(path).unwrap();
        assert_eq!(uri, "file:///project/left%5Cside");
        assert_eq!(file_uri_to_path(&uri).unwrap(), Path::new(path));
    }

    #[cfg(windows)]
    #[test]
    fn canonical_folder_inputs_export_as_drive_uris_and_reopen_the_same_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let plain = dir.path().join("比较 #;%.txt");
        std::fs::write(&plain, b"folder input").unwrap();
        let canonical = plain.canonicalize().unwrap();
        // GetFinalPathNameByHandle can also restore the on-disk casing of TEMP.
        // Compare the same spelling with and without the verbatim drive prefix.
        let canonical = canonical.to_str().unwrap();
        let drive_path = canonical.strip_prefix(r"\\?\").unwrap();
        let uri = path_to_file_uri(canonical).unwrap();
        assert_eq!(uri, path_to_file_uri(drive_path).unwrap());
        assert_eq!(
            std::fs::read(file_uri_to_path(&uri).unwrap()).unwrap(),
            b"folder input"
        );
        let old_uri = uri.replacen("file:///", "file:////%3F/", 1);
        assert_eq!(
            std::fs::read(file_uri_to_path(&old_uri).unwrap()).unwrap(),
            b"folder input"
        );
    }

    #[cfg(windows)]
    #[test]
    fn verbatim_trailing_dot_remains_distinct_from_an_ordinary_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let ordinary = root.join("same");
        let dotted = root.join("same.");
        std::fs::write(&ordinary, b"ordinary").unwrap();
        std::fs::write(&dotted, b"dotted").unwrap();
        for (path, expected) in [
            (&ordinary, b"ordinary".as_slice()),
            (&dotted, b"dotted".as_slice()),
        ] {
            let uri = path_to_file_uri(path.to_str().unwrap()).unwrap();
            assert_eq!(
                std::fs::read(file_uri_to_path(&uri).unwrap()).unwrap(),
                expected
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn unc_drive_and_reserved_components_keep_their_windows_path_semantics() {
        // These are lexical operations. No network share or device is opened.
        for (absolute, uri) in [
            (
                r"\\?\UNC\server\share\中.txt",
                "file:////server/share/%E4%B8%AD.txt",
            ),
            (r"\\?\C:\src\CONSOLE.cpp", "file:///C:/src/CONSOLE.cpp"),
            (
                r"\\?\C:\src\CON.backup.txt",
                "file:////%3F/C:/src/CON.backup.txt",
            ),
            (r"\\?\C:\src\LPT².txt", "file:////%3F/C:/src/LPT%C2%B2.txt"),
            (
                r"\\?\UNC\server\share\name ",
                "file:////%3F/UNC/server/share/name%20",
            ),
        ] {
            assert_eq!(path_to_file_uri(absolute).unwrap(), uri);
            if uri.starts_with("file:////%3F/") {
                assert_eq!(file_uri_to_path(uri).unwrap(), Path::new(absolute));
            }
        }
        assert_eq!(
            file_uri_to_path("file:////%3F/UNC/server/share/a").unwrap(),
            Path::new(r"\\?\UNC\server\share\a")
        );
    }

    #[test]
    fn rejects_comparison_without_uris() {
        let text = "[Comparison]\ntype = Folder\n";
        assert!(parse_saved_comparison(text).is_err());
        assert!(parse_saved_comparison("[Other]\ntype = File\nuris = file:///C:/a").is_err());
    }

    #[test]
    fn a_missing_uri_cannot_turn_a_three_way_session_into_a_pair() {
        for uris in [
            "file:///C:/left;;file:///C:/right",
            ";file:///C:/mid;file:///C:/right",
        ] {
            let text = format!("[Comparison]\ntype = Merge\nuris = {uris}\n");
            assert!(parse_saved_comparison(&text).is_err(), "{uris}");
        }
        let text = "[Comparison]\ntype = File\nuris = file:///C:/a%3Bb;file:///C:/c;\n";
        let saved = parse_saved_comparison(text).unwrap();
        assert_eq!(saved.paths.len(), 2);
        assert!(saved.paths[0].ends_with("a;b"));
    }

    #[test]
    fn wrapped_ini_uri_list_preserves_order_view_and_decoders() {
        let text = "[Comparison]\r\n  type = File\r\n  uris =\r\n    file:///C:/left%20a;\r\n    file:///C:/right\r\n  # codecomparison-file-view: text\r\n  # codecomparison-decoders: GB2312;auto\r\n";
        let saved = parse_saved_comparison(text).unwrap();
        assert!(saved.paths[0].ends_with("/left a"));
        assert!(saved.paths[1].ends_with("/right"));
        assert_eq!(saved.file_view, Some(SavedFileView::Text));
        assert_eq!(saved.encodings, [Some("GB2312".to_owned()), None]);
    }

    #[test]
    fn invalid_percent_encoding_is_an_error_instead_of_slicing_unicode() {
        for uri in [
            "file:///C:/work/a%中文.txt",
            "file:///C:/work/a%00.txt",
            "file://remote/work/a.txt",
        ] {
            assert!(
                parse_saved_comparison(&format!("[Comparison]\ntype = File\nuris = {uri}"))
                    .is_err()
            );
        }
        let saved = parse_saved_comparison(
            "[Comparison]\ntype = File\nuris = file://localhost/C:/x/%E4%B8%AD.txt",
        )
        .unwrap();
        assert!(saved.paths[0].ends_with("中.txt"));
    }
}
