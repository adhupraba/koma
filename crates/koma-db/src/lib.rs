//! Koma's two `SQLite` files: `library.db`, which a scan can rebuild, and `user.db`, which nothing can.
//!
//! The crate opens them, brings them to the current version, backs `user.db` up before that, and finds and replaces
//! damaged files (ADR-0027). [`UserDb`] reads and writes what `user.db` holds, and a [`LibraryBatch`] what
//! `library.db` holds. Every call blocks; run them on a thread that may.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod databases;
mod error;
mod files;
mod jobs;
mod library;
mod queries;
mod schema;
mod sqlite;
mod title;
mod user;

pub use databases::{
    Backup, Databases, LibraryState, UserFile, UserState, check_files, look_at_user,
    restore_backup, set_aside,
};
pub use error::{DbError, DbFile};
pub use library::{ItemDetails, ItemMetadata, LibraryBatch};
pub use user::UserDb;
