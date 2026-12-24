//! Koma's two `SQLite` files: `library.db`, which a scan can rebuild, and `user.db`, which nothing can.
//!
//! So far the crate opens them, brings them to the current version, backs `user.db` up before that, and finds and
//! replaces damaged files (ADR-0027). Every call blocks; run them on a thread that may.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod databases;
mod error;
mod files;
mod schema;
mod sqlite;

pub use databases::{
    Backup, Databases, LibraryState, UserState, check_files, restore_backup, set_aside,
};
pub use error::{DbError, DbFile};
