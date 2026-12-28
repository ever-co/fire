// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's model catalog and disk planning (spec F05).
//!
//! In this milestone the crate answers two questions from data that was verified when the
//! knowledge base was synced, and changes nothing:
//!
//! * [`catalog`](catalog::catalog) — what exists: every model entry of the release with each of
//!   its files joined to its artifact pin, and a coded problem for everything that did not join.
//! * [`disk_plan`](disk::disk_plan) — what one of those files would cost on each of this
//!   machine's volumes, against the free space the probe reported.
//!
//! Both are pure: no file is read, no socket opened, no clock asked.
//!
//! Behind the `store` feature (spec F05, §10) the crate is also the store itself: what a run
//! fetched, under the state root, each file named by the SHA-256 of the pin it was verified
//! against.
//!
//! * [`Store::fetch`] — one download by artifact id: under the release's host policy before
//!   the first request and before every redirect, resumable, counted against the pin while it
//!   arrives, and verified from the disk before the file is given its stored name.
//! * [`path_of`], [`Store::verify`], [`Store::remove`], [`files_of`] — where a verified file
//!   is, whether it still is the pin's, the one way it is removed, and what the store holds.
//! * [`development_source`] — a folder that stands in for the hosts, for a release trusted
//!   as development and for no other.
//! * [`Store::read_found`], [`adoptable`] — the digests of files found on this machine whose
//!   size is a pin's, read once by a run that holds the lock and remembered; and the found file
//!   a pin is, by what is remembered and still true (D-F05-46).
//!
//! * [`Store::adopt`] — a file found on this machine whose bytes are a pin's, brought in by a
//!   link or a copy without a download, and never moved or changed (D-F05-45).
//!
//! Gated models and garbage collection arrive later as the modules `gated` and `gc`; nothing
//! here has to move to make room for them.

#![forbid(unsafe_code)]

#[cfg(feature = "store")]
mod adopt;
pub mod candidates;
pub mod catalog;
pub mod disk;
#[cfg(feature = "store")]
mod fetch;
#[cfg(feature = "store")]
mod folder;
#[cfg(feature = "store")]
mod found;
#[cfg(feature = "store")]
mod limits;
#[cfg(feature = "store")]
mod live;
#[cfg(feature = "store")]
mod source;
#[cfg(feature = "store")]
mod store;

#[cfg(feature = "store")]
pub use adopt::Bring;
pub use candidates::{size_class_from, untested_catalog, untested_line};
pub use catalog::{catalog, for_slot, offered};
pub use disk::{FoundLink, adoption_disk_plan, disk_plan};
#[cfg(feature = "store")]
pub use fetch::{Consent, FetchOptions, Progress, Via, Watch, https};
#[cfg(feature = "store")]
pub use folder::{
    LaidOut, Link, folder_id, folder_of, folder_place, folder_standing, folders_of_build,
};
#[cfg(feature = "store")]
pub use found::{Candidate, FOUND_FILES, adoptable, remembered};
#[cfg(feature = "store")]
pub use limits::Limits;
#[cfg(feature = "store")]
pub use live::LiveMedia;
#[cfg(feature = "store")]
pub use source::{DirTransport, development_source};
#[cfg(feature = "store")]
pub use store::{
    DOWNLOADS, Store, StoreError, Stored, Wrap, files_of, path_of, place_of, stored_path,
};
