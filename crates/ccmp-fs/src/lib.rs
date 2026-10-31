//! Filesystem scanning, folder comparison and filters (M0 placeholder).
//!
//! Planned API:
//! - `scan_tree(root, options) -> TreeSnapshot`
//! - `compare(a, b, options) -> Vec<EntryDiff>`
//! - filename glob filters (shell syntax) and text filters
//! - copy / trash / watch helpers

#![deny(missing_docs)]
