//! Headless command-line interface for CodeComparison.
//!
//! M0/M2 scope: `ccmp diff A B` prints a line diff, `ccmp merge BASE LOCAL
//! REMOTE` performs a true three-way merge. The full Meld-compatible option
//! set (`-L`, `--diff`, `--comparison-file`, ...) arrives with M5.

use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// CodeComparison command line.
#[derive(Debug, Parser)]
#[command(name = "ccmp", version, about = "Fast cross-platform diff and merge")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Compare two text files or compare raw bytes.
    Diff {
        /// Left / base file.
        left: PathBuf,
        /// Right / target file.
        right: PathBuf,
        /// Diff algorithm.
        #[arg(long, value_enum, default_value_t = AlgorithmArg::Histogram)]
        algorithm: AlgorithmArg,
        /// Print machine-readable JSON instead of a patch.
        #[arg(long)]
        json: bool,
        /// Compare by byte offset, without text decoding.
        #[arg(long, conflicts_with_all = ["left_encoding", "right_encoding", "compare_eol"])]
        binary: bool,
        /// Override decoding on the left, e.g. UTF-8, GB2312, GB18030.
        #[arg(long)]
        left_encoding: Option<String>,
        /// Override decoding on the right.
        #[arg(long)]
        right_encoding: Option<String>,
        /// Count differences in LF, CRLF and CR as changes.
        #[arg(long)]
        compare_eol: bool,
    },
    /// Three-way merge of LOCAL and REMOTE against a common BASE.
    Merge {
        /// Common ancestor.
        base: PathBuf,
        /// Local side.
        local: PathBuf,
        /// Remote side.
        remote: PathBuf,
        /// Override decoding of the common ancestor (default: auto).
        #[arg(long)]
        base_encoding: Option<String>,
        /// Override decoding of the local input.
        #[arg(long)]
        local_encoding: Option<String>,
        /// Override decoding of the remote input.
        #[arg(long)]
        remote_encoding: Option<String>,
        /// Write the merge result to this file instead of stdout.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Conflict-marker style.
        #[arg(long, value_enum, default_value_t = StyleArg::Merge)]
        style: StyleArg,
        /// Resolve conflicts in favour of one side.
        #[arg(long, value_enum)]
        favor: Option<FavorArg>,
        /// Print the merge report as JSON, including when writing an output file.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum AlgorithmArg {
    Histogram,
    Myers,
}

impl From<AlgorithmArg> for ccmp_core::Algorithm {
    fn from(value: AlgorithmArg) -> Self {
        match value {
            AlgorithmArg::Histogram => ccmp_core::Algorithm::Histogram,
            AlgorithmArg::Myers => ccmp_core::Algorithm::Myers,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum StyleArg {
    Merge,
    Diff3,
    Zdiff3,
}

impl From<StyleArg> for ccmp_core::merge3::MergeStyle {
    fn from(value: StyleArg) -> Self {
        match value {
            StyleArg::Merge => ccmp_core::merge3::MergeStyle::Merge,
            StyleArg::Diff3 => ccmp_core::merge3::MergeStyle::Diff3,
            StyleArg::Zdiff3 => ccmp_core::merge3::MergeStyle::Zdiff3,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum FavorArg {
    Local,
    Remote,
}

impl From<FavorArg> for ccmp_core::merge3::Favor {
    fn from(value: FavorArg) -> Self {
        match value {
            FavorArg::Local => ccmp_core::merge3::Favor::Local,
            FavorArg::Remote => ccmp_core::merge3::Favor::Remote,
        }
    }
}

/// Run the CLI with an explicit argument list (testable). Returns the process
/// exit code: 0 on success, 1 when a merge leaves conflicts.
pub fn run<I, T>(args: I) -> Result<i32, Box<dyn std::error::Error>>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let cli = Cli::parse_from(args);
    match cli.command {
        Command::Diff {
            left,
            right,
            algorithm,
            json,
            binary,
            left_encoding,
            right_encoding,
            compare_eol,
        } => {
            if binary {
                diff_bytes(&left, &right, json)?;
            } else {
                diff_files(
                    &left,
                    &right,
                    algorithm.into(),
                    json,
                    [left_encoding.as_deref(), right_encoding.as_deref()],
                    compare_eol,
                )?;
            }
            Ok(0)
        }
        Command::Merge {
            base,
            local,
            remote,
            base_encoding,
            local_encoding,
            remote_encoding,
            output,
            style,
            favor,
            json,
        } => merge_files(
            [&base, &local, &remote],
            [
                base_encoding.as_deref(),
                local_encoding.as_deref(),
                remote_encoding.as_deref(),
            ],
            output.as_deref(),
            style.into(),
            favor.map(Into::into).unwrap_or_default(),
            json,
        ),
    }
}

fn load_text(
    path: &std::path::Path,
    encoding: Option<&str>,
) -> Result<ccmp_io::LoadedText, ccmp_io::IoError> {
    ccmp_io::load_bytes_with_encoding(&ccmp_io::load_raw_file(path)?, encoding)
}

fn diff_files(
    left: &std::path::Path,
    right: &std::path::Path,
    algorithm: ccmp_core::Algorithm,
    as_json: bool,
    encodings: [Option<&str>; 2],
    compare_eol: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let a = load_text(left, encodings[0])?;
    let b = load_text(right, encodings[1])?;
    if a.is_binary || b.is_binary {
        return Err("binary input; use ccmp diff --binary or choose the text encoding".into());
    }
    let to_side = |loaded: ccmp_io::LoadedText| {
        let side = ccmp_core::DiffSide::new(loaded.text);
        if !compare_eol {
            return side;
        }
        let tags = loaded.mixed_endings.map_or_else(
            || vec![loaded.eol.line_tag(); side.line_count().saturating_sub(1) as usize],
            |styles| styles.into_iter().map(ccmp_io::Eol::line_tag).collect(),
        );
        side.with_line_tags(tags)
    };
    let base = to_side(a);
    let target = to_side(b);
    let diff = ccmp_core::diff_pair(&base, &target, algorithm);
    let mut out = BufWriter::new(io::stdout().lock());
    if as_json {
        serde_json::to_writer_pretty(&mut out, &diff)?;
        writeln!(out)?;
        out.flush()?;
        return Ok(());
    }
    for chunk in diff.changes() {
        writeln!(
            out,
            "@@ -{}..{} +{}..{} ({})",
            chunk.base.start,
            chunk.base.end,
            chunk.target.start,
            chunk.target.end,
            chunk.kind.tag()
        )?;
        for row in chunk.base.clone() {
            writeln!(out, "-{}", base.line(row).expect("diff range within base"))?;
        }
        for row in chunk.target.clone() {
            writeln!(
                out,
                "+{}",
                target.line(row).expect("diff range within target")
            )?;
        }
    }
    out.flush()?;
    Ok(())
}

fn diff_bytes(
    left: &std::path::Path,
    right: &std::path::Path,
    json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let ([left_bytes, right_bytes], differences) = ccmp_io::binary_counts(left, right)?;
    let mut out = io::stdout().lock();
    if json {
        writeln!(
            out,
            "{}",
            serde_json::json!({ "left_bytes": left_bytes, "right_bytes": right_bytes, "changed_bytes": differences })
        )?;
    } else {
        writeln!(
            out,
            "{differences} differing bytes ({left_bytes} left, {right_bytes} right)"
        )?;
    }
    out.flush()?;
    Ok(())
}

fn merge_files(
    paths: [&std::path::Path; 3],
    encodings: [Option<&str>; 3],
    output: Option<&std::path::Path>,
    style: ccmp_core::merge3::MergeStyle,
    favor: ccmp_core::merge3::Favor,
    as_json: bool,
) -> Result<i32, Box<dyn std::error::Error>> {
    let base = load_text(paths[0], encodings[0])?;
    let local = load_text(paths[1], encodings[1])?;
    let remote = load_text(paths[2], encodings[2])?;
    if [&base, &local, &remote]
        .iter()
        .any(|text| text.is_binary || text.lossy)
    {
        return Err("merge requires text inputs that can be decoded without loss".into());
    }
    let merged = ccmp_core::merge3::merge3(&base.text, &local.text, &remote.text, style, favor);

    if let Some(path) = output {
        ccmp_io::save_atomic(path, merged.text.as_bytes())?;
    }
    if as_json {
        let mut out = BufWriter::new(io::stdout().lock());
        serde_json::to_writer_pretty(&mut out, &merged)?;
        writeln!(out)?;
        out.flush()?;
    } else if output.is_none() {
        let mut out = io::stdout().lock();
        out.write_all(merged.text.as_bytes())?;
        out.flush()?;
    }

    if merged.conflicts > 0 {
        writeln!(
            io::stderr().lock(),
            "ccmp: {} conflict(s)",
            merged.conflicts
        )?;
        return Ok(1);
    }
    Ok(0)
}

/// Entry point used by `src/main.rs`.
pub fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    match run(std::env::args_os()) {
        Ok(0) => {}
        Ok(code) => std::process::exit(code),
        Err(err) => {
            let _ = writeln!(io::stderr().lock(), "ccmp: {err}");
            std::process::exit(1);
        }
    }
}
