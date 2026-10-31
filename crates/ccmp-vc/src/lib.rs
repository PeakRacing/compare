//! Version-control adapters (M0 placeholder).
//!
//! Planned adapters: Git, Mercurial, Subversion, Bazaar, Darcs, CVS.
//! All adapters expose a common entry/state model and shell out to the VCS
//! executable rather than linking a VCS library.

#![deny(missing_docs)]

/// States a versioned path can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    /// Unchanged.
    Same,
    /// Locally modified.
    Modified,
    /// Newly added / untracked.
    New,
    /// Deleted from the working tree.
    Missing,
    /// Removed from the index but present locally.
    Removed,
    /// Merge conflict.
    Conflict,
    /// Ignored by the VCS.
    Ignored,
    /// Not under version control.
    Unversioned,
    /// The adapter failed to determine the state.
    Error,
}
