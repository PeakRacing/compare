//! Encoding, line-ending, line-index and atomic-save primitives.
//!
//! Text is normalised to `\n` line endings in memory. The original encoding,
//! BOM and dominant line ending are recorded so a save can restore them.

use std::borrow::Cow;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Hard cap for a single text document loaded by the desktop app.
pub const DEFAULT_MAX_BYTES: u64 = 128 * 1024 * 1024;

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
    let path = path.as_ref();
    let meta = fs::metadata(path).map_err(|source| IoError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    if meta.len() > opts.max_bytes {
        return Err(IoError::TooLarge {
            path: path.to_path_buf(),
            size: meta.len(),
            limit: opts.max_bytes,
        });
    }
    let bytes = fs::read(path).map_err(|source| IoError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(load_bytes(&bytes, opts))
}

/// Decode and analyse an in-memory byte buffer.
pub fn load_bytes(bytes: &[u8], opts: LoadOptions) -> LoadedText {
    let byte_len = bytes.len() as u64;
    let (bom, body) = split_bom(bytes);
    let is_binary = !matches!(
        bom,
        Bom::Utf16Le | Bom::Utf16Be | Bom::Utf32Le | Bom::Utf32Be
    ) && looks_binary(body);

    let decoded = decode(body, bom, opts.detect_encoding);
    let (text, eol, mixed_eol) = normalise_newlines(decoded.text);
    let line_count = count_lines(&text);
    LoadedText {
        text,
        encoding: decoded.encoding,
        bom,
        eol,
        mixed_eol,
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
        Bom::Utf8 => Decoded {
            text: decode_utf8_lossy(bytes).0,
            encoding: "UTF-8".into(),
            lossy: decode_utf8_lossy(bytes).1,
        },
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
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_owned(), false),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}

fn decode_utf16(bytes: &[u8], le: bool) -> Decoded {
    let units = bytes.chunks_exact(2).map(|c| {
        if le {
            u16::from_le_bytes([c[0], c[1]])
        } else {
            u16::from_be_bytes([c[0], c[1]])
        }
    });
    let mut lossy = bytes.len() % 2 != 0;
    let mut text = String::with_capacity(bytes.len() / 2);
    for ch in char::decode_utf16(units) {
        match ch {
            Ok(c) => text.push(c),
            Err(_) => {
                lossy = true;
                text.push('\u{fffd}');
            }
        }
    }
    Decoded {
        text,
        encoding: if le { "UTF-16LE" } else { "UTF-16BE" }.into(),
        lossy,
    }
}

fn decode_utf32(bytes: &[u8], le: bool) -> Decoded {
    let mut lossy = bytes.len() % 4 != 0;
    let mut text = String::with_capacity(bytes.len() / 4);
    for chunk in bytes.chunks_exact(4) {
        let value = if le {
            u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        } else {
            u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        };
        match char::from_u32(value) {
            Some(c) => text.push(c),
            None => {
                lossy = true;
                text.push('\u{fffd}');
            }
        }
    }
    Decoded {
        text,
        encoding: if le { "UTF-32LE" } else { "UTF-32BE" }.into(),
        lossy,
    }
}

fn normalise_newlines(text: String) -> (String, Eol, bool) {
    let bytes = text.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut cr = 0usize;
    let mut first_crlf = usize::MAX;
    let mut first_lf = usize::MAX;
    let mut first_cr = usize::MAX;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    if crlf == 0 {
                        first_crlf = i;
                    }
                    crlf += 1;
                    i += 2;
                    continue;
                }
                if cr == 0 {
                    first_cr = i;
                }
                cr += 1;
            }
            b'\n' => {
                if lf == 0 {
                    first_lf = i;
                }
                lf += 1;
            }
            _ => {}
        }
        i += 1;
    }

    let kinds = usize::from(crlf > 0) + usize::from(lf > 0) + usize::from(cr > 0);
    let mixed = kinds > 1;
    // Most frequent wins; on a tie the style that occurs first wins.
    let mut best = (Eol::Lf, 0usize, usize::MAX);
    for (kind, count, first) in [
        (Eol::CrLf, crlf, first_crlf),
        (Eol::Lf, lf, first_lf),
        (Eol::Cr, cr, first_cr),
    ] {
        if count > best.1 || (count == best.1 && count > 0 && first < best.2) {
            best = (kind, count, first);
        }
    }
    let eol = best.0;

    if !text.contains('\r') {
        return (text, eol, mixed);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    (out, eol, mixed)
}

fn count_lines(text: &str) -> u32 {
    let mut lines: u32 = 1;
    for b in text.as_bytes() {
        if *b == b'\n' {
            lines = lines.saturating_add(1);
        }
    }
    lines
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
/// not be represented in the target legacy encoding (they are written as
/// numeric character references by `encoding_rs`).
pub fn encode_text(
    text: &str,
    eol: Eol,
    encoding: &str,
    bom: Bom,
) -> Result<(Vec<u8>, bool), IoError> {
    let eol_bytes = eol.bytes();
    let mut joined: Cow<'_, str> = if text.contains('\n') {
        let mut out = String::with_capacity(text.len() + text.len() / 16);
        let mut first = true;
        for part in text.split('\n') {
            if !first {
                out.push_str(std::str::from_utf8(eol_bytes).unwrap_or("\n"));
            }
            first = false;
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
            let (cow, _used, had_errors) = enc.encode(&joined);
            (cow.into_owned(), had_errors)
        }
    };

    if !bom_bytes.is_empty() {
        let mut with_bom = Vec::with_capacity(bom_bytes.len() + bytes.len());
        with_bom.extend_from_slice(bom_bytes);
        with_bom.append(&mut bytes);
        bytes = with_bom;
    }
    // Avoid keeping an unnecessary allocations alive during the copy.
    let _ = &mut joined;
    Ok((bytes, had_errors))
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
    let path = path.as_ref();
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
        let _ = fs::set_permissions(tmp.path(), perms);
    }
    tmp.persist(path).map_err(|err| IoError::Save {
        path: path.to_path_buf(),
        source: err.error,
    })?;
    #[cfg(unix)]
    {
        // Best effort: make the rename durable.
        if let Ok(dir_file) = fs::File::open(dir) {
            let _ = dir_file.sync_all();
        }
    }
    Ok(())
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
    fn detects_legacy_encoding() {
        let doc = loaded(b"caf\xe9\n");
        assert!(!doc.lossy);
        assert_eq!(doc.text, "café\n");
        assert_ne!(doc.encoding, "UTF-8");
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
}
