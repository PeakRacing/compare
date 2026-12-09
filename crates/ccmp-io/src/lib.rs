//! Encoding, line-ending, line-index and atomic-save primitives.
//!
//! Text is normalised to `\n` line endings in memory. The original encoding,
//! BOM and dominant line ending are recorded so a save can restore them.

use std::borrow::Cow;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

mod gb2312;
#[cfg(windows)]
mod windows_path;
#[cfg(windows)]
pub use windows_path::ordinary_windows_path;

/// Hard cap for a single text document loaded by the desktop app.
pub const DEFAULT_MAX_BYTES: u64 = 128 * 1024 * 1024;

/// Last filename suffix for format detection, including suffix-only names like `.PNG`.
pub fn format_suffix(path: &Path) -> Option<&str> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .or_else(|| path.file_name()?.to_str()?.strip_prefix('.'))
}

/// A line ending style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Eol {
    Lf,
    CrLf,
    Cr,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Eol::Lf => "lf",
            Eol::CrLf => "crlf",
            Eol::Cr => "cr",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Eol::Lf => b"\n",
            Eol::CrLf => b"\r\n",
            Eol::Cr => b"\r",
        }
    }

    /// Nonzero tag for text comparisons that include line ending style.
    pub fn line_tag(self) -> u8 {
        match self {
            Eol::Lf => 1,
            Eol::CrLf => 2,
            Eol::Cr => 3,
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label.to_ascii_lowercase().as_str() {
            "lf" | "unix" | "\n" => Some(Eol::Lf),
            "crlf" | "windows" | "dos" | "\r\n" => Some(Eol::CrLf),
            "cr" | "mac" | "\r" => Some(Eol::Cr),
            _ => None,
        }
    }
}

/// Byte-order mark carried by a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bom {
    None,
    Utf8,
    Utf16Le,
    Utf16Be,
    Utf32Le,
    Utf32Be,
}

impl Bom {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Bom::None => b"",
            Bom::Utf8 => b"\xef\xbb\xbf",
            Bom::Utf16Le => b"\xff\xfe",
            Bom::Utf16Be => b"\xfe\xff",
            Bom::Utf32Le => b"\xff\xfe\x00\x00",
            Bom::Utf32Be => b"\x00\x00\xfe\xff",
        }
    }
}

/// The result of decoding a file into an in-memory string.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedText {
    /// Text decoded and normalised to `\n` line endings.
    pub text: String,
    /// Canonical encoding label, e.g. `UTF-8` or `windows-1252`.
    pub encoding: String,
    pub bom: Bom,
    /// Dominant line ending (the one used when saving unless changed).
    pub eol: Eol,
    /// True when the source mixed line endings; `eol` is still the dominant one.
    pub mixed_eol: bool,
    /// Per-newline styles when a file has more than one line ending style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mixed_endings: Option<Vec<Eol>>,
    /// True when decoding had to replace invalid byte sequences.
    pub lossy: bool,
    /// Best-effort binary detection. Binary documents are not diffed as text.
    pub is_binary: bool,
    pub byte_len: u64,
    pub line_count: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct LoadOptions {
    pub detect_encoding: bool,
    pub max_bytes: u64,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            detect_encoding: true,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum IoError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{path} is too large ({size} bytes, limit {limit} bytes)")]
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    #[error("unsupported encoding {0}")]
    UnsupportedEncoding(String),
    #[error("line ending map does not match the text")]
    InvalidEndings,
    #[error("{0} changed on disk")]
    ExternalChange(PathBuf),
    #[error("cannot save {path}: {source}")]
    Save {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Load a path from disk with default options.
pub fn load_file(path: impl AsRef<Path>) -> Result<LoadedText, IoError> {
    load_file_with(path, LoadOptions::default())
}

pub fn load_file_with(path: impl AsRef<Path>, opts: LoadOptions) -> Result<LoadedText, IoError> {
    Ok(load_bytes(
        &read_bounded(path.as_ref(), opts.max_bytes)?,
        opts,
    ))
}

/// Read raw bytes for binary comparison, without any text decoding.
pub fn load_raw_file(path: &Path) -> Result<Vec<u8>, IoError> {
    read_bounded(path, DEFAULT_MAX_BYTES)
}

/// Digest of the raw bytes, before decoding or line ending normalization.
pub type FileFingerprint = [u8; 32];

pub fn fingerprint(bytes: &[u8]) -> FileFingerprint {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).into()
}

pub fn load_file_versioned(path: &Path) -> Result<(LoadedText, FileFingerprint), IoError> {
    load_file_as(path, None)
}

/// Read and fingerprint the original bytes, with optional explicit decoding.
pub fn load_file_as(
    path: &Path,
    encoding: Option<&str>,
) -> Result<(LoadedText, FileFingerprint), IoError> {
    let options = LoadOptions::default();
    let bytes = read_bounded(path, options.max_bytes)?;
    let loaded = load_bytes_with_encoding(&bytes, encoding)?;
    Ok((loaded, fingerprint(&bytes)))
}

pub fn file_fingerprint(path: &Path) -> Result<Option<FileFingerprint>, IoError> {
    use sha2::Digest as _;

    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(IoError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    let meta = regular_file_metadata(path, &file)?;
    check_size(path, meta.len(), DEFAULT_MAX_BYTES)?;
    let mut digest = sha2::Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0;
    loop {
        let count = file.read(&mut buffer).map_err(|source| IoError::Read {
            path: path.to_owned(),
            source,
        })?;
        if count == 0 {
            return Ok(Some(digest.finalize().into()));
        }
        size += count as u64;
        check_size(path, size, DEFAULT_MAX_BYTES)?;
        digest.update(&buffer[..count]);
    }
}

fn regular_file_metadata(path: &Path, file: &fs::File) -> Result<fs::Metadata, IoError> {
    let metadata = file.metadata().map_err(|source| IoError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.is_file() {
        return Err(IoError::Read {
            path: path.to_owned(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"),
        });
    }
    Ok(metadata)
}

fn check_size(path: &Path, size: u64, limit: u64) -> Result<(), IoError> {
    if size > limit {
        return Err(IoError::TooLarge {
            path: path.to_path_buf(),
            size,
            limit,
        });
    }
    Ok(())
}

fn open_bounded(path: &Path, limit: u64) -> Result<(fs::File, u64), IoError> {
    let before = fs::metadata(path).map_err(|source| IoError::Read {
        path: path.to_owned(),
        source,
    })?;
    if !before.is_file() {
        return Err(IoError::Read {
            path: path.to_owned(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"),
        });
    }
    let file = fs::File::open(path).map_err(|source| IoError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let size = regular_file_metadata(path, &file)?.len();
    check_size(path, size, limit)?;
    Ok((file, size))
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, IoError> {
    let (file, size) = open_bounded(path, limit)?;
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| IoError::Read {
            path: path.to_owned(),
            source,
        })?;
    check_size(path, bytes.len() as u64, limit)?;
    Ok(bytes)
}

/// Count bytes on each side and at differing offsets, including the longer tail.
/// Both inputs follow the same regular-file and size checks as `load_raw_file`.
pub fn binary_counts(left: &Path, right: &Path) -> Result<([u64; 2], u64), IoError> {
    const BLOCK: usize = 64 * 1024;
    let paths = [left, right];
    let mut files = [
        open_bounded(left, DEFAULT_MAX_BYTES)?.0,
        open_bounded(right, DEFAULT_MAX_BYTES)?.0,
    ];
    let mut buffers = [Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK)];
    let mut done = [false; 2];
    let mut sizes = [0; 2];
    let mut changes = 0;
    while !done.iter().all(|&eof| eof) {
        for side in 0..2 {
            let buf = &mut buffers[side];
            buf.clear();
            if !done[side] {
                // Fill to a common byte boundary even when an OS read is short.
                (&mut files[side])
                    .take(BLOCK as u64)
                    .read_to_end(buf)
                    .map_err(|source| IoError::Read {
                        path: paths[side].to_owned(),
                        source,
                    })?;
                sizes[side] += buf.len() as u64;
                check_size(paths[side], sizes[side], DEFAULT_MAX_BYTES)?;
                done[side] = buf.len() < BLOCK;
            }
        }
        let [a, b] = &buffers;
        let common = a.len().min(b.len());
        if a[..common] != b[..common] {
            changes += a.iter().zip(b).filter(|(x, y)| x != y).count() as u64;
        }
        changes += a.len().abs_diff(b.len()) as u64;
    }
    Ok((sizes, changes))
}

/// Decode and analyse an in-memory byte buffer.
pub fn load_bytes(bytes: &[u8], opts: LoadOptions) -> LoadedText {
    let byte_len = bytes.len() as u64;
    let (bom, body) = split_bom(bytes);
    let decoded = decode(body, bom, opts.detect_encoding);
    loaded_text(decoded, bom, auto_binary_body(bom, body), byte_len)
}

/// Classify the same bounded prefix as the automatic text decoder without decoding it.
pub fn auto_detect_binary(bytes: &[u8]) -> bool {
    let (bom, body) = split_bom(bytes);
    auto_binary_body(bom, body)
}

fn auto_binary_body(bom: Bom, body: &[u8]) -> bool {
    !matches!(
        bom,
        Bom::Utf16Le | Bom::Utf16Be | Bom::Utf32Le | Bom::Utf32Be
    ) && looks_binary(body)
}

/// Decode already loaded bytes using the same encoding rules as `load_file_as`.
pub fn load_bytes_with_encoding(
    bytes: &[u8],
    encoding: Option<&str>,
) -> Result<LoadedText, IoError> {
    match encoding.filter(|label| !label.eq_ignore_ascii_case("auto")) {
        Some(label) => load_bytes_as(bytes, label),
        None => Ok(load_bytes(bytes, LoadOptions::default())),
    }
}

/// Decode using an explicit label. EUC-CN selects strict GB 2312. The
/// GB2312 label retains the GBK behavior of older comparison records.
pub fn load_bytes_as(bytes: &[u8], label: &str) -> Result<LoadedText, IoError> {
    let expected_bom = match label.to_ascii_uppercase().as_str() {
        "UTF-8" | "UTF8" => Bom::Utf8,
        "UTF-16LE" => Bom::Utf16Le,
        "UTF-16BE" => Bom::Utf16Be,
        "UTF-32LE" => Bom::Utf32Le,
        "UTF-32BE" => Bom::Utf32Be,
        _ => Bom::None,
    };
    // With an explicit UTF-16LE decoder, FF FE 00 00 is a BOM followed by NUL.
    let (bom, body) = bytes
        .strip_prefix(expected_bom.bytes())
        .map_or((Bom::None, bytes), |rest| (expected_bom, rest));
    let decoded = if expected_bom != Bom::None {
        decode(body, expected_bom, false)
    } else if label.eq_ignore_ascii_case(gb2312::NAME) {
        let (text, lossy) = gb2312::decode(body);
        Decoded {
            text,
            encoding: gb2312::NAME.into(),
            lossy,
        }
    } else {
        let encoding = encoding_rs::Encoding::for_label(label.as_bytes())
            .filter(|encoding| encoding.name() != "replacement")
            .ok_or_else(|| IoError::UnsupportedEncoding(label.into()))?;
        let (text, lossy) = encoding.decode_without_bom_handling(body);
        Decoded {
            text: text.into_owned(),
            encoding: encoding.name().to_owned(),
            lossy,
        }
    };
    let binary = looks_binary(decoded.text.as_bytes());
    Ok(loaded_text(decoded, bom, binary, bytes.len() as u64))
}

fn loaded_text(decoded: Decoded, bom: Bom, is_binary: bool, byte_len: u64) -> LoadedText {
    let (text, eol, mixed_endings, line_count) = normalise_newlines(decoded.text);
    LoadedText {
        text,
        encoding: decoded.encoding,
        bom,
        eol,
        mixed_eol: mixed_endings.is_some(),
        mixed_endings,
        lossy: decoded.lossy || is_binary,
        is_binary,
        byte_len,
        line_count,
    }
}

struct Decoded {
    text: String,
    encoding: String,
    lossy: bool,
}

fn split_bom(bytes: &[u8]) -> (Bom, &[u8]) {
    // UTF-32LE starts with the UTF-16LE BOM; check the longer marker first.
    if bytes.starts_with(&[0xff, 0xfe, 0x00, 0x00]) {
        (Bom::Utf32Le, &bytes[4..])
    } else if bytes.starts_with(&[0x00, 0x00, 0xfe, 0xff]) {
        (Bom::Utf32Be, &bytes[4..])
    } else if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        (Bom::Utf8, &bytes[3..])
    } else if bytes.starts_with(&[0xff, 0xfe]) {
        (Bom::Utf16Le, &bytes[2..])
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        (Bom::Utf16Be, &bytes[2..])
    } else {
        (Bom::None, bytes)
    }
}

fn looks_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(8192)];
    sample.contains(&0)
}

fn decode(bytes: &[u8], bom: Bom, detect: bool) -> Decoded {
    match bom {
        Bom::Utf8 => {
            let (text, lossy) = decode_utf8_lossy(bytes);
            Decoded {
                text,
                encoding: "UTF-8".into(),
                lossy,
            }
        }
        Bom::Utf16Le => decode_utf16(bytes, true),
        Bom::Utf16Be => decode_utf16(bytes, false),
        Bom::Utf32Le => decode_utf32(bytes, true),
        Bom::Utf32Be => decode_utf32(bytes, false),
        Bom::None => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                return Decoded {
                    text: s.to_owned(),
                    encoding: "UTF-8".into(),
                    lossy: false,
                };
            }
            if !detect {
                let (text, lossy) = decode_utf8_lossy(bytes);
                return Decoded {
                    text,
                    encoding: "UTF-8".into(),
                    lossy,
                };
            }
            let mut detector =
                chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
            detector.feed(bytes, true);
            let enc = detector.guess(None, chardetng::Utf8Detection::Allow);
            let (cow, _used, had_errors) = enc.decode(bytes);
            let mut text = cow.into_owned();
            // A detected BOM should not remain as U+FEFF.
            if text.starts_with('\u{feff}') {
                text.remove(0);
            }
            Decoded {
                text,
                encoding: enc.name().to_owned(),
                lossy: had_errors,
            }
        }
    }
}

fn decode_utf8_lossy(bytes: &[u8]) -> (String, bool) {
    match String::from_utf8_lossy(bytes) {
        Cow::Borrowed(s) => (s.to_owned(), false),
        Cow::Owned(s) => (s, true),
    }
}

fn decode_utf16(bytes: &[u8], le: bool) -> Decoded {
    let codec = if le {
        encoding_rs::UTF_16LE
    } else {
        encoding_rs::UTF_16BE
    };
    let (text, lossy) = codec.decode_without_bom_handling(bytes);
    Decoded {
        text: text.into_owned(),
        encoding: codec.name().into(),
        lossy,
    }
}

fn decode_utf32(bytes: &[u8], le: bool) -> Decoded {
    let (chunks, remainder) = bytes.as_chunks::<4>();
    let truncated = !remainder.is_empty();
    let mut lossy = truncated;
    let mut text = String::with_capacity(bytes.len() / 4);
    for &chunk in chunks {
        let value = if le {
            u32::from_le_bytes(chunk)
        } else {
            u32::from_be_bytes(chunk)
        };
        match char::from_u32(value) {
            Some(c) => text.push(c),
            None => {
                lossy = true;
                text.push('\u{fffd}');
            }
        }
    }
    if truncated {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    Decoded {
        text,
        encoding: if le { "UTF-32LE" } else { "UTF-32BE" }.into(),
        lossy,
    }
}

fn normalise_newlines(text: String) -> (String, Eol, Option<Vec<Eol>>, u32) {
    let bytes = text.as_bytes();
    if memchr::memchr(b'\r', bytes).is_none() {
        let line_count = memchr::memchr_iter(b'\n', bytes).count() as u32 + 1;
        return (text, Eol::Lf, None, line_count);
    }

    let feeds = memchr::memchr_iter(b'\n', bytes).count();
    let returns = memchr::memchr_iter(b'\r', bytes);
    if feeds + returns.clone().count() > bytes.len() / 8 {
        // Resuming the vector search and copying short slices at each match
        // costs more when separators make up a large share of the input.
        return normalise_dense_newlines(&text, feeds);
    }

    // The separators are ASCII, so every split preserves the UTF-8 boundaries.
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let mut crlf = 0usize;
    let mut cr = 0usize;
    let mut first_crlf = usize::MAX;
    let mut first_cr = usize::MAX;
    for at in returns {
        out.push_str(&text[from..at]);
        out.push('\n');
        from = at + 1;
        if bytes.get(from) == Some(&b'\n') {
            if crlf == 0 {
                first_crlf = at;
            }
            crlf += 1;
            from += 1;
        } else {
            if cr == 0 {
                first_cr = at;
            }
            cr += 1;
        }
    }
    out.push_str(&text[from..]);

    let lf = feeds - crlf;
    let line_count = (feeds + cr) as u32 + 1;
    let kinds = usize::from(crlf > 0) + usize::from(lf > 0) + usize::from(cr > 0);
    let mut first_lf = usize::MAX;
    let endings = (kinds > 1).then(|| {
        let mut endings = Vec::with_capacity(feeds + cr);
        for at in memchr::memchr2_iter(b'\r', b'\n', bytes) {
            let style = if bytes[at] == b'\r' {
                if bytes.get(at + 1) == Some(&b'\n') {
                    Eol::CrLf
                } else {
                    Eol::Cr
                }
            } else {
                if at > 0 && bytes[at - 1] == b'\r' {
                    continue;
                }
                first_lf = first_lf.min(at);
                Eol::Lf
            };
            endings.push(style);
        }
        endings
    });

    let eol = preferred_ending([
        (Eol::CrLf, crlf, first_crlf),
        (Eol::Lf, lf, first_lf),
        (Eol::Cr, cr, first_cr),
    ]);
    (out, eol, endings, line_count)
}

fn preferred_ending(counts: [(Eol, usize, usize); 3]) -> Eol {
    // On a tie, use the first style in the original file.
    let mut best = (Eol::Lf, 0, usize::MAX);
    for (kind, count, first) in counts {
        if count > best.1 || (count == best.1 && count > 0 && first < best.2) {
            best = (kind, count, first);
        }
    }
    best.0
}

fn normalise_dense_newlines(text: &str, feeds: usize) -> (String, Eol, Option<Vec<Eol>>, u32) {
    let bytes = text.as_bytes();
    let mut crlf = 0;
    let mut cr = 0;
    let mut first_crlf = usize::MAX;
    let mut first_lf = usize::MAX;
    let mut first_cr = usize::MAX;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\r' if bytes.get(at + 1) == Some(&b'\n') => {
                if crlf == 0 {
                    first_crlf = at;
                }
                crlf += 1;
                at += 2;
                continue;
            }
            b'\r' => {
                if cr == 0 {
                    first_cr = at;
                }
                cr += 1;
            }
            b'\n' if first_lf == usize::MAX => first_lf = at,
            _ => {}
        }
        at += 1;
    }
    let lf = feeds - crlf;
    let eol = preferred_ending([
        (Eol::CrLf, crlf, first_crlf),
        (Eol::Lf, lf, first_lf),
        (Eol::Cr, cr, first_cr),
    ]);
    let kinds = usize::from(crlf > 0) + usize::from(lf > 0) + usize::from(cr > 0);
    let mut endings = (kinds > 1).then(|| Vec::with_capacity(feeds + cr));
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\r' {
            let style = if chars.peek() == Some(&'\n') {
                chars.next();
                Eol::CrLf
            } else {
                Eol::Cr
            };
            if let Some(endings) = &mut endings {
                endings.push(style);
            }
            out.push('\n');
        } else {
            if character == '\n'
                && let Some(endings) = &mut endings
            {
                endings.push(Eol::Lf);
            }
            out.push(character);
        }
    }
    (out, eol, endings, (feeds + cr) as u32 + 1)
}

/// Line-start index over a normalised (`\n`-only) text.
#[derive(Debug, Clone)]
pub struct LineIndex {
    starts: Vec<u32>,
    text_len: u32,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = Vec::with_capacity(64);
        starts.push(0u32);
        for (i, b) in text.as_bytes().iter().enumerate() {
            if *b == b'\n' {
                starts.push((i + 1) as u32);
            }
        }
        Self {
            starts,
            text_len: text.len() as u32,
        }
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    pub fn line_start(&self, line: usize) -> Option<usize> {
        self.starts.get(line).map(|v| *v as usize)
    }

    /// Byte range of a line excluding its trailing newline.
    pub fn line_range(&self, line: usize) -> Option<std::ops::Range<usize>> {
        let start = *self.starts.get(line)? as usize;
        let end = match self.starts.get(line + 1) {
            Some(next) if *next as usize > start => *next as usize - 1,
            Some(next) => *next as usize,
            None => self.text_len as usize,
        };
        Some(start..end)
    }

    pub fn line_text<'a>(&self, text: &'a str, line: usize) -> Option<&'a str> {
        let range = self.line_range(line)?;
        text.get(range)
    }

    /// Returns the line containing `offset`, clamped to the last line.
    pub fn line_of_offset(&self, offset: usize) -> usize {
        match self.starts.binary_search(&(offset as u32)) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }
}

/// Encode a normalised text using the requested encoding, EOL and BOM.
///
/// Returns the bytes plus a flag indicating that one or more characters could
/// not be represented in the target encoding. Clients must check the flag
/// before saving. EUC-CN returns an empty buffer on an unrepresentable character.
pub fn encode_text(
    text: &str,
    eol: Eol,
    encoding: &str,
    bom: Bom,
) -> Result<(Vec<u8>, bool), IoError> {
    encode_text_with_endings(text, eol, encoding, bom, None)
}

/// Encode text while preserving the style of individual newlines in mixed files.
pub fn encode_text_with_endings(
    text: &str,
    eol: Eol,
    encoding: &str,
    bom: Bom,
    endings: Option<&[Eol]>,
) -> Result<(Vec<u8>, bool), IoError> {
    let joined: Cow<'_, str> = if endings.is_some() || (eol != Eol::Lf && text.contains('\n')) {
        let mut out = String::with_capacity(text.len() + text.len() / 16);
        let mut bare_cr_before_empty_line = false;
        for (index, part) in text.split('\n').enumerate() {
            if index != 0 {
                let mut style = match endings {
                    Some(styles) => *styles.get(index - 1).ok_or(IoError::InvalidEndings)?,
                    None => eol,
                };
                // A bare CR followed immediately by LF would decode as one
                // separator. Keep the first CR and emit a distinct CRLF.
                if bare_cr_before_empty_line && style == Eol::Lf {
                    style = Eol::CrLf;
                }
                out.push_str(std::str::from_utf8(style.bytes()).expect("ASCII line ending"));
                bare_cr_before_empty_line = style == Eol::Cr && part.is_empty();
            }
            out.push_str(part);
        }
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    };
    // UTF-16/32 encoders below write their own BOM.
    let bom_bytes = match bom {
        Bom::Utf16Le | Bom::Utf16Be | Bom::Utf32Le | Bom::Utf32Be => &[][..],
        _ => bom.bytes(),
    };

    let (mut bytes, had_errors) = match encoding.to_ascii_uppercase().as_str() {
        "UTF-8" | "UTF8" => (joined.as_bytes().to_vec(), false),
        gb2312::NAME => return Ok(gb2312::encode(&joined)),
        "UTF-16LE" | "UTF-16BE" => {
            let le = encoding.eq_ignore_ascii_case("UTF-16LE");
            (encode_utf16(&joined, le, bom != Bom::None), false)
        }
        "UTF-32LE" | "UTF-32BE" => {
            let le = encoding.eq_ignore_ascii_case("UTF-32LE");
            (encode_utf32(&joined, le, bom != Bom::None), false)
        }
        _ => {
            let enc = encoding_rs::Encoding::for_label(encoding.as_bytes())
                .ok_or_else(|| IoError::UnsupportedEncoding(encoding.to_owned()))?;
            let (bytes, used, had_errors) = enc.encode(&joined);
            // Legacy encoders can accept an alias (e.g. Shift_JIS yen) and
            // produce bytes that decode as another character. Borrowed output
            // is already byte-identical UTF-8 or pass-through ASCII.
            let lossy = had_errors
                || (matches!(bytes, Cow::Owned(_))
                    && !decodes_to_text(used, &bytes, joined.as_bytes()));
            (bytes.into_owned(), lossy)
        }
    };

    if !bom_bytes.is_empty() {
        let mut with_bom = Vec::with_capacity(bom_bytes.len() + bytes.len());
        with_bom.extend_from_slice(bom_bytes);
        with_bom.append(&mut bytes);
        bytes = with_bom;
    }
    Ok((bytes, had_errors))
}

fn decodes_to_text(
    codec: &'static encoding_rs::Encoding,
    mut bytes: &[u8],
    mut expected: &[u8],
) -> bool {
    let mut decoder = codec.new_decoder_without_bom_handling();
    let mut buffer = [0u8; 8192];
    loop {
        let (result, read, written) =
            decoder.decode_to_utf8_without_replacement(bytes, &mut buffer, true);
        let Some(rest) = expected.strip_prefix(&buffer[..written]) else {
            return false;
        };
        expected = rest;
        bytes = &bytes[read..];
        match result {
            encoding_rs::DecoderResult::InputEmpty => return expected.is_empty(),
            encoding_rs::DecoderResult::OutputFull => continue,
            encoding_rs::DecoderResult::Malformed(..) => return false,
        }
    }
}

fn encode_utf16(text: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2 + 2);
    if bom {
        out.extend_from_slice(if le { b"\xff\xfe" } else { b"\xfe\xff" });
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&if le {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        });
    }
    out
}

fn encode_utf32(text: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 4 + 4);
    if bom {
        out.extend_from_slice(if le {
            b"\xff\xfe\x00\x00"
        } else {
            b"\x00\x00\xfe\xff"
        });
    }
    for c in text.chars() {
        let value = c as u32;
        out.extend_from_slice(&if le {
            value.to_le_bytes()
        } else {
            value.to_be_bytes()
        });
    }
    out
}

/// Write `bytes` to `path` atomically (temp file in the same directory +
/// rename), preserving the existing file's permissions.
pub fn save_atomic(path: impl AsRef<Path>, bytes: &[u8]) -> Result<(), IoError> {
    stage_atomic_write(path.as_ref(), bytes)?.replace(None, |_| Ok(()))
}

/// Stage a write, then recheck the expected bytes immediately before replacing
/// the file. An absent target is created without clobbering a concurrent create.
pub fn save_atomic_checked(
    path: &Path,
    bytes: &[u8],
    expected: Option<FileFingerprint>,
) -> Result<(), IoError> {
    stage_atomic_write(path, bytes)?.replace_checked(expected, |_| Ok(()))
}

/// Fully written temporary file kept beside its destination until replacement.
pub struct StagedWrite<'a> {
    path: &'a Path,
    temp: tempfile::NamedTempFile,
}

/// Prepare an atomic write without changing the destination.
pub fn stage_atomic_write<'a>(path: &'a Path, bytes: &[u8]) -> Result<StagedWrite<'a>, IoError> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let existing_perms = fs::metadata(path).ok().map(|m| m.permissions());

    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|source| IoError::Save {
        path: path.to_path_buf(),
        source,
    })?;
    tmp.write_all(bytes).map_err(|source| IoError::Save {
        path: path.to_path_buf(),
        source,
    })?;
    tmp.as_file_mut().flush().map_err(|source| IoError::Save {
        path: path.to_path_buf(),
        source,
    })?;
    tmp.as_file().sync_all().map_err(|source| IoError::Save {
        path: path.to_path_buf(),
        source,
    })?;
    if let Some(perms) = existing_perms {
        fs::set_permissions(tmp.path(), perms).map_err(|source| IoError::Save {
            path: path.to_owned(),
            source,
        })?;
    }
    Ok(StagedWrite { path, temp: tmp })
}

impl StagedWrite<'_> {
    /// Recheck the destination digest and then validate its binding immediately
    /// before replacement. Dropping this write leaves the destination untouched.
    pub fn replace_checked(
        self,
        expected: Option<FileFingerprint>,
        validate_binding: impl FnMut(&Path) -> Result<(), IoError>,
    ) -> Result<(), IoError> {
        self.replace(Some(expected), validate_binding)
    }

    fn replace(
        self,
        check: Option<Option<FileFingerprint>>,
        mut validate_binding: impl FnMut(&Path) -> Result<(), IoError>,
    ) -> Result<(), IoError> {
        let Self { path, mut temp } = self;
        let mut retry_delays = [8, 16, 32, 64].into_iter();
        loop {
            if let Some(expected) = check
                && (fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
                    || file_fingerprint(path)? != expected)
            {
                return Err(IoError::ExternalChange(path.to_owned()));
            }
            validate_binding(path)?;
            let persisted = if check == Some(None) {
                temp.persist_noclobber(path)
            } else {
                temp.persist(path)
            };
            let Err(err) = persisted else { break };
            // Windows readers that omit FILE_SHARE_DELETE can briefly block a rename.
            // Keep the staged bytes and repeat both checks before attempting it again.
            if cfg!(windows)
                && matches!(err.error.raw_os_error(), Some(5 | 32 | 33))
                && let Some(delay) = retry_delays.next()
            {
                temp = err.file;
                std::thread::sleep(std::time::Duration::from_millis(delay));
                continue;
            }
            return Err(
                if check == Some(None) && err.error.kind() == io::ErrorKind::AlreadyExists {
                    IoError::ExternalChange(path.to_owned())
                } else {
                    IoError::Save {
                        path: path.to_owned(),
                        source: err.error,
                    }
                },
            );
        }
        #[cfg(unix)]
        {
            // Best effort: make the rename durable.
            let dir = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            if let Ok(dir_file) = fs::File::open(dir) {
                let _ = dir_file.sync_all();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(bytes: &[u8]) -> LoadedText {
        load_bytes(bytes, LoadOptions::default())
    }

    #[test]
    fn detects_lf_and_crlf() {
        let lf = loaded(b"a\nb\nc\n");
        assert_eq!(lf.eol, Eol::Lf);
        assert!(!lf.mixed_eol);
        assert_eq!(lf.line_count, 4);

        let crlf = loaded(b"a\r\nb\r\n");
        assert_eq!(crlf.eol, Eol::CrLf);
        assert!(!crlf.mixed_eol);
        assert_eq!(crlf.text, "a\nb\n");
        assert_eq!(crlf.line_count, 3);
    }

    #[test]
    fn detects_mixed_endings() {
        let doc = loaded(b"a\nb\r\nc\rd");
        assert!(doc.mixed_eol);
        assert_eq!(doc.text, "a\nb\nc\nd");
        assert_eq!(doc.eol, Eol::Lf);
    }

    #[test]
    fn mixed_endings_and_legacy_chinese_round_trip() {
        let bytes = b"\xd6\xd0\xce\xc4\r\na\nb\rc";
        let loaded = load_bytes_as(bytes, "gb2312").unwrap();
        assert_eq!(loaded.text, "中文\na\nb\nc");
        assert!(loaded.mixed_eol);
        assert!(!loaded.lossy);
        let (saved, lossy) = encode_text_with_endings(
            &loaded.text,
            loaded.eol,
            &loaded.encoding,
            loaded.bom,
            loaded.mixed_endings.as_deref(),
        )
        .unwrap();
        assert!(!lossy);
        assert_eq!(saved, bytes);
    }

    #[test]
    fn newline_normalisation_preserves_all_short_mixed_sequences() {
        let alphabet = ["\r", "\n", "a", "中", "🧪"];
        for length in 0..=6 {
            for mut number in 0..alphabet.len().pow(length) {
                let mut input = String::new();
                for _ in 0..length {
                    input.push_str(alphabet[number % alphabet.len()]);
                    number /= alphabet.len();
                }

                let mut reference = Vec::new();
                let mut chars = input.chars().peekable();
                while let Some(character) = chars.next() {
                    match character {
                        '\r' if chars.peek() == Some(&'\n') => {
                            chars.next();
                            reference.push(Eol::CrLf);
                        }
                        '\r' => reference.push(Eol::Cr),
                        '\n' => reference.push(Eol::Lf),
                        _ => {}
                    }
                }
                let mut best = (Eol::Lf, 0);
                for &style in &reference {
                    let frequency = reference.iter().filter(|&&other| other == style).count();
                    if frequency > best.1 {
                        best = (style, frequency);
                    }
                }
                let mixed = reference.iter().any(|&style| style != best.0);
                let padded = format!("{}{}", "a".repeat(48), input);
                for input in [input.as_str(), padded.as_str()] {
                    let actual = load_bytes(input.as_bytes(), Default::default());
                    assert_eq!(actual.text, input.replace("\r\n", "\n").replace('\r', "\n"));
                    assert_eq!(actual.line_count as usize, reference.len() + 1, "{input:?}");
                    assert_eq!(actual.eol, best.0, "{input:?}");
                    assert_eq!(actual.mixed_eol, mixed, "{input:?}");
                    assert_eq!(
                        actual.mixed_endings.as_deref(),
                        mixed.then_some(reference.as_slice()),
                        "{input:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn mixed_cr_and_lf_do_not_merge_across_an_empty_line() {
        let text = "甲\n\n尾\n";
        let endings = [Eol::Cr, Eol::Lf, Eol::Lf];
        let (bytes, lossy) =
            encode_text_with_endings(text, Eol::Lf, "UTF-8", Bom::Utf8, Some(&endings)).unwrap();
        assert!(!lossy);
        assert_eq!(bytes, "\u{feff}甲\r\r\n尾\n".as_bytes());
        let decoded = load_bytes_as(&bytes, "UTF-8").unwrap();
        assert_eq!(decoded.text, text);
        assert_eq!(
            decoded.mixed_endings.unwrap(),
            [Eol::Cr, Eol::CrLf, Eol::Lf]
        );
    }

    #[test]
    fn explicit_utf16_bom_followed_by_nul_roundtrips() {
        let input = b"\xff\xfe\0\0\x2d\x4e";
        let doc = load_bytes_as(input, "UTF-16LE").unwrap();
        assert_eq!(doc.text, "\0中");
        assert_eq!(doc.bom, Bom::Utf16Le);
        assert_eq!(
            encode_text(&doc.text, doc.eol, &doc.encoding, doc.bom)
                .unwrap()
                .0,
            input
        );
    }

    #[test]
    fn truncated_unicode_shows_the_damaged_tail_in_both_byte_orders() {
        for (label, marker, width) in [
            ("UTF-16LE", Bom::Utf16Le, 2),
            ("UTF-16BE", Bom::Utf16Be, 2),
            ("UTF-32LE", Bom::Utf32Le, 4),
            ("UTF-32BE", Bom::Utf32Be, 4),
        ] {
            let (mut input, _) = encode_text("中🧪\n", Eol::CrLf, label, marker).unwrap();
            let complete = input.len();
            input.resize(complete + width - 1, 0xff);
            for tail in 1..width {
                let input = &input[..complete + tail];
                for doc in [loaded(input), load_bytes_as(input, label).unwrap()] {
                    assert_eq!(doc.text, "中🧪\n�", "{label}");
                    assert!(doc.lossy);
                    assert_eq!(doc.eol, Eol::CrLf);
                }
            }
        }
    }

    #[test]
    fn explicit_utf16_without_bom_is_text() {
        let bytes = [0x2d, 0x4e, 0x0a, 0x00];
        let loaded = load_bytes_as(&bytes, "UTF-16LE").unwrap();
        assert_eq!(loaded.text, "中\n");
        assert!(!loaded.is_binary);
        assert_eq!(loaded.bom, Bom::None);
    }

    #[test]
    fn handles_empty_and_no_final_newline() {
        let empty = loaded(b"");
        assert_eq!(empty.line_count, 1);
        assert_eq!(empty.eol, Eol::Lf);

        let no_final = loaded(b"a\nb");
        assert_eq!(no_final.line_count, 2);
        assert_eq!(no_final.text, "a\nb");

        let final_nl = loaded(b"a\nb\n");
        assert_eq!(final_nl.line_count, 3);
    }

    #[test]
    fn utf8_bom_roundtrip() {
        let doc = loaded(b"\xef\xbb\xbfhello\n");
        assert_eq!(doc.bom, Bom::Utf8);
        assert_eq!(doc.text, "hello\n");
        assert_eq!(doc.encoding, "UTF-8");
        let (bytes, errs) = encode_text(&doc.text, doc.eol, &doc.encoding, doc.bom).unwrap();
        assert!(!errs);
        assert_eq!(bytes, b"\xef\xbb\xbfhello\n");
    }

    #[test]
    fn utf16_roundtrip() {
        let original = "héllo\n世界\n";
        let (bytes, _) = encode_text(original, Eol::Lf, "UTF-16LE", Bom::Utf16Le).unwrap();
        assert_eq!(&bytes[..2], b"\xff\xfe");
        let doc = loaded(&bytes);
        assert_eq!(doc.encoding, "UTF-16LE");
        assert_eq!(doc.bom, Bom::Utf16Le);
        assert_eq!(doc.text, original);
        let (saved, errs) = encode_text(&doc.text, doc.eol, &doc.encoding, doc.bom).unwrap();
        assert!(!errs);
        assert_eq!(saved, bytes);
    }

    #[test]
    fn utf16be_roundtrip() {
        let original = "hello\nworld\n";
        let (bytes, _) = encode_text(original, Eol::Lf, "UTF-16BE", Bom::Utf16Be).unwrap();
        let doc = loaded(&bytes);
        assert_eq!(doc.encoding, "UTF-16BE");
        assert_eq!(doc.text, original);
    }

    #[test]
    fn utf32_roundtrip() {
        let original = "a\nΩ\n";
        let (bytes, _) = encode_text(original, Eol::Lf, "UTF-32LE", Bom::Utf32Le).unwrap();
        let doc = loaded(&bytes);
        assert_eq!(doc.encoding, "UTF-32LE");
        assert_eq!(doc.bom, Bom::Utf32Le);
        assert_eq!(doc.text, original);
    }

    #[test]
    fn legacy_save_checks_characters_after_the_first_decode_buffer() {
        let prefix = "円".repeat(5000);
        for (tail, lossy) in [
            ("¥", true),
            ("‾", true),
            ("−", true),
            ("円", false),
            ("~", false),
        ] {
            let text = format!("{prefix}{tail}\n");
            let (bytes, changed) = encode_text(&text, Eol::CrLf, "Shift_JIS", Bom::None).unwrap();
            assert_eq!(changed, lossy, "{tail}");
            assert_eq!(
                load_bytes_as(&bytes, "Shift_JIS").unwrap().text == text,
                !lossy
            );
        }
    }

    #[test]
    fn detects_legacy_encoding() {
        let doc = loaded(b"caf\xe9\n");
        assert!(!doc.lossy);
        assert_eq!(doc.text, "café\n");
        assert_ne!(doc.encoding, "UTF-8");
    }

    #[test]
    fn strict_gb2312_keeps_the_legacy_decoder_separate() {
        let punctuation = b"\xa1\xa4\xa1\xaa";
        let legacy = load_bytes_as(punctuation, "GB2312").unwrap();
        let strict = load_bytes_as(punctuation, "euc-cn").unwrap();
        assert_eq!(legacy.text, "·—");
        assert_eq!(legacy.encoding, "GBK");
        assert_eq!(strict.text, "・―");
        assert_eq!(strict.encoding, "EUC-CN");
        assert_eq!(strict.bom, Bom::None);

        let extension = b"\x81\x40\r\n";
        assert_eq!(load_bytes_as(extension, "GB2312").unwrap().text, "丂\n");
        let damaged = load_bytes_as(extension, "EUC-CN").unwrap();
        assert!(damaged.lossy && !damaged.is_binary);
        assert_eq!(damaged.text, "\u{fffd}@\n");
        assert_eq!(damaged.eol, Eol::CrLf);
        for unrepresentable in ['丂', '·', '—', '🧪'] {
            assert_eq!(
                encode_text(&unrepresentable.to_string(), Eol::Lf, "EUC-CN", Bom::None).unwrap(),
                (Vec::new(), true)
            );
        }
    }

    #[test]
    fn invalid_utf8_without_detection_is_lossy() {
        let doc = load_bytes(
            b"a\xffb",
            LoadOptions {
                detect_encoding: false,
                ..Default::default()
            },
        );
        assert!(doc.lossy);
        assert!(doc.text.contains('\u{fffd}'));
    }

    #[test]
    fn detects_binary() {
        let doc = loaded(b"\x00\x01\x02binary");
        assert!(doc.is_binary);
    }

    #[test]
    fn crlf_save_roundtrip() {
        let (bytes, _) = encode_text("a\nb\n", Eol::CrLf, "UTF-8", Bom::None).unwrap();
        assert_eq!(bytes, b"a\r\nb\r\n");
    }

    #[test]
    fn line_index_maps_offsets() {
        let text = "ab\ncd\n\nef";
        let idx = LineIndex::new(text);
        assert_eq!(idx.line_count(), 4);
        assert_eq!(idx.line_text(text, 0), Some("ab"));
        assert_eq!(idx.line_text(text, 1), Some("cd"));
        assert_eq!(idx.line_text(text, 2), Some(""));
        assert_eq!(idx.line_text(text, 3), Some("ef"));
        assert_eq!(idx.line_of_offset(0), 0);
        assert_eq!(idx.line_of_offset(2), 0);
        assert_eq!(idx.line_of_offset(3), 1);
        assert_eq!(idx.line_of_offset(text.len()), 3);
    }

    #[test]
    fn save_atomic_replaces_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.txt");
        fs::write(&path, b"old").unwrap();
        save_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[cfg(windows)]
    #[test]
    fn checked_replace_revalidates_after_a_windows_reader_blocks_rename() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.txt");
        for external_edit in [false, true] {
            fs::write(&path, b"old").unwrap();
            let expected = file_fingerprint(&path).unwrap();
            let staged = stage_atomic_write(&path, b"draft").unwrap();
            // Allow reading and writing, but hold off replacement until first validation.
            let mut reader = Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(3)
                    .open(&path)
                    .unwrap(),
            );
            let mut checks = 0;
            let result = staged.replace_checked(expected, |_| {
                checks += 1;
                if checks == 1 && external_edit {
                    fs::write(&path, b"outside").unwrap();
                } else if checks == 2 {
                    drop(reader.take());
                }
                Ok(())
            });
            if external_edit {
                assert!(matches!(result, Err(IoError::ExternalChange(_))));
                assert_eq!(fs::read(&path).unwrap(), b"outside");
            } else {
                result.unwrap();
                assert_eq!(checks, 2);
                assert_eq!(fs::read(&path).unwrap(), b"draft");
            }
        }
    }
}
