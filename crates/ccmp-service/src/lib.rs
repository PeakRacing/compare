//! Shared document, comparison and save operations for desktop frontends.

mod binary;
mod document;
#[cfg(feature = "folders")]
mod folder;
mod line_edit;
mod pair;
mod pair_runtime;
#[cfg(feature = "images")]
pub mod raster;
#[cfg(feature = "repositories")]
pub mod repository;
pub mod system;
pub mod text_tools;
mod triple;

pub use binary::{BinaryComparison, BinaryRow};
#[cfg(feature = "folders")]
pub use ccmp_archive::ARCHIVE_EXTENSIONS;
pub use ccmp_core::SyncPoint;
#[cfg(feature = "folders")]
pub use ccmp_fs::{
    EntryKind as FolderEntryKind, FileState as FolderFileState, Node as FolderNode,
    RootListing as FolderRootListing, RootListingRow as FolderRootListingRow,
    ScanOptions as FolderScanOptions, parse_exclusion_patterns,
};
pub use ccmp_io::{Eol, format_suffix};
pub use document::*;
#[cfg(feature = "folders")]
pub use folder::*;
pub use line_edit::CopyDirection;
pub use pair::*;
pub use pair_runtime::*;
pub use triple::*;
