//! Read-only archive virtual filesystem (M0 placeholder).
//!
//! Built-in support target: zip (deflate/bzip2/zstd) and tar
//! (none/gz/bz2/xz/zstd). External helpers add 7z, rar, cab, iso, deb, rpm,
//! cpio, lha and xar. Archives are always read-only.

#![deny(missing_docs)]
