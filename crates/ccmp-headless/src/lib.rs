//! Headless command-line interface for CodeComparison.
//!
//! M0/M2 scope: `ccmp diff A B` prints a line diff, `ccmp merge BASE LOCAL
//! REMOTE` performs a true three-way merge. The full Meld-compatible option
//! set (`-L`, `--diff`, `--comparison-file`, ...) arrives with M5.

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
    /// Compare two text files and print a patch.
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
    },
    /// Three-way merge of LOCAL and REMOTE against a common BASE.
    Merge {
        /// Common ancestor.
        base: PathBuf,
        /// Local side.
        local: PathBuf,
        /// Remote side.
        remote: PathBuf,
        /// Write the merge result to this file instead of stdout.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Conflict-marker style.
        #[arg(long, value_enum, default_value_t = StyleArg::Merge)]
        style: StyleArg,
        /// Resolve conflicts in favour of one side.
        #[arg(long, value_enum)]
        favor: Option<FavorArg>,
        /// Print machine-readable JSON instead of merged text.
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
        } => {
            diff_files(&left, &right, algorithm.into(), json)?;
            Ok(0)
        }
        Command::Merge {
            base,
            local,
            remote,
            output,
            style,
            favor,
            json,
        } => merge_files(
            &base,
            &local,
            &remote,
            output.as_deref(),
            style.into(),
            favor.map(Into::into).unwrap_or_default(),
            json,
        ),
    }
}

fn diff_files(
    left: &std::path::Path,
    right: &std::path::Path,
    algorithm: ccmp_core::Algorithm,
    as_json: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let a = ccmp_io::load_file(left)?;
    let b = ccmp_io::load_file(right)?;
    let base = ccmp_core::DiffSide::new(a.text);
    let target = ccmp_core::DiffSide::new(b.text);
    let diff = ccmp_core::diff_pair(&base, &target, algorithm);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&diff)?);
        return Ok(());
    }
    let mut out = String::new();
    for chunk in diff.changes() {
        out.push_str(&format!(
            "@@ -{}..{} +{}..{} ({})\n",
            chunk.base.start,
            chunk.base.end,
            chunk.target.start,
            chunk.target.end,
            chunk.kind.tag()
        ));
        for line in base
            .lines()
            .skip(chunk.base.start as usize)
            .take(chunk.base_len() as usize)
        {
            out.push_str(&format!("-{line}\n"));
        }
        for line in target
            .lines()
            .skip(chunk.target.start as usize)
            .take(chunk.target_len() as usize)
        {
            out.push_str(&format!("+{line}\n"));
        }
    }
    print!("{out}");
    Ok(())
}

fn merge_files(
    base: &std::path::Path,
    local: &std::path::Path,
    remote: &std::path::Path,
    output: Option<&std::path::Path>,
    style: ccmp_core::merge3::MergeStyle,
    favor: ccmp_core::merge3::Favor,
    as_json: bool,
) -> Result<i32, Box<dyn std::error::Error>> {
    let base = ccmp_io::load_file(base)?;
    let local = ccmp_io::load_file(local)?;
    let remote = ccmp_io::load_file(remote)?;
    let merged = ccmp_core::merge3::merge3(&base.text, &local.text, &remote.text, style, favor);

    if as_json {
        println!("{}", serde_json::to_string_pretty(&merged)?);
    } else if let Some(path) = output {
        ccmp_io::save_atomic(path, merged.text.as_bytes())?;
    } else {
        print!("{}", merged.text);
    }

    if merged.conflicts > 0 {
        eprintln!("ccmp: {} conflict(s)", merged.conflicts);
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
            eprintln!("ccmp: {err}");
            std::process::exit(1);
        }
    }
}
