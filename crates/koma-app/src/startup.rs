//! Start-up: the data folder is taken, then the databases are opened, and the user is asked before a lost or damaged
//! `user.db` is replaced. After damage that showed while Koma ran, both files are checked first. [`Startup`] decides;
//! [`open_databases`] does what it says to the real files.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use koma_db::{
    Backup, Databases, DbError, DbFile, UserFile, check_files, look_at_user, restore_backup,
    set_aside,
};
use koma_platform::{InstanceError, InstanceLock};

use crate::damage::{self, Marks, Note, is_sound, marks};

/// The data folder, held by this process alone. What opens a database takes it, so the lock always comes first.
pub struct DataFolder {
    folder: PathBuf,
    /// Held until this is dropped.
    _lock: InstanceLock,
}

/// Written by hand, not derived, because the path holds the user's name.
impl fmt::Debug for DataFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataFolder").finish_non_exhaustive()
    }
}

impl DataFolder {
    /// Creates `folder` if needed and takes the single-instance lock in it.
    ///
    /// # Errors
    /// [`InstanceError::AlreadyRunning`] when another Koma has it.
    pub fn take(folder: &Path) -> Result<DataFolder, InstanceError> {
        InstanceLock::acquire(folder).map(|lock| DataFolder {
            folder: folder.to_path_buf(),
            _lock: lock,
        })
    }

    /// Where the data is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.folder
    }
}

/// Why `user.db` cannot be used as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// It is damaged, or something else.
    Damaged,
    /// It is gone or empty, and there are backups.
    Missing,
}

/// What the user is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question {
    /// What happened.
    pub cause: Cause,
    /// Whether a backup can be restored.
    pub can_restore: bool,
}

/// What the user says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Restore the newest usable backup.
    Restore,
    /// Go on with a new, empty `user.db`.
    StartEmpty,
    /// Do not start, and change nothing.
    Quit,
}

/// What to do next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Look at `user.db`.
    Look,
    /// Check both files, because damage was noted.
    Check,
    /// Set `library.db` aside.
    SetLibraryAside,
    /// Open the databases.
    Open,
    /// Ask the user.
    Ask(Question),
    /// Restore a backup.
    Restore,
    /// Set `user.db` aside.
    SetAside,
    /// The databases are open; this backup was restored before.
    Run(Option<Backup>),
    /// Do not start.
    Quit,
    /// Do not start, because of this.
    Fail(DbError),
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// What [`Step::Look`] found.
    Looked(Result<UserFile, DbError>),
    /// What [`Step::Check`] found in each file.
    Checked {
        /// In `library.db`.
        library: Result<(), DbError>,
        /// In `user.db`.
        user: Result<(), DbError>,
    },
    /// Whether [`Step::SetLibraryAside`] worked.
    LibrarySetAside(Result<(), DbError>),
    /// Whether [`Step::Open`] worked.
    Opened(Result<(), DbError>),
    /// The answer to [`Step::Ask`].
    Answered(Answer),
    /// What [`Step::Restore`] did.
    Restored(Result<Backup, DbError>),
    /// Whether [`Step::SetAside`] worked.
    SetAside(Result<(), DbError>),
}

/// Decides the start-up, one step for each event. It does nothing to the files itself. The first step is
/// [`Step::Look`].
#[derive(Debug, Default)]
pub struct Startup {
    /// How many backups there were when `user.db` was looked at.
    backups: usize,
    /// The last question that was asked.
    question: Option<Question>,
    /// Whether a restore has failed, which can leave a restored copy behind.
    restore_failed: bool,
    /// The backup that took the place of `user.db`.
    restored: Option<Backup>,
    /// What the last sessions left.
    marks: Marks,
    /// What to do with the note of a rebuild once the databases are open.
    note: Note,
}

impl Startup {
    /// A start that has not looked at anything yet, in a data folder with these marks.
    #[must_use]
    pub fn new(marks: Marks) -> Startup {
        Startup {
            marks,
            ..Startup::default()
        }
    }

    /// What to do with the note of a rebuild at [`Step::Run`].
    #[must_use]
    pub fn note(&self) -> Note {
        self.note
    }

    /// The step after `event`. An event that the step before cannot have caused gives [`Step::Quit`].
    pub fn next(&mut self, event: Event) -> Step {
        match event {
            Event::Looked(Ok(user)) => {
                self.backups = user.backups;
                if user.missing && user.backups > 0 {
                    self.ask(Cause::Missing, true)
                } else if self.marks.check {
                    Step::Check
                } else {
                    Step::Open
                }
            }
            Event::Checked { library, user } => self.checked(&library, &user),
            Event::LibrarySetAside(Ok(())) => Step::Open,
            // A repair that fails must not keep the user from the films. The damage shows again and is noted again.
            Event::LibrarySetAside(Err(_)) => {
                self.note = Note::Keep;
                Step::Open
            }
            Event::Opened(Ok(())) => Step::Run(self.restored),
            Event::Opened(Err(DbError::Damaged(DbFile::User) | DbError::Foreign(DbFile::User))) => {
                // A restored file that is damaged is not restored again.
                self.ask(Cause::Damaged, self.backups > 0 && self.restored.is_none())
            }
            Event::Answered(answer) => self.answered(answer),
            Event::Restored(Ok(backup)) => {
                self.restored = Some(backup);
                Step::Open
            }
            Event::Restored(Err(error)) => {
                self.restore_failed = true;
                // These say that no backup is usable; anything else may work at the next try.
                let can_restore = !matches!(
                    error,
                    DbError::NoBackup
                        | DbError::Damaged(_)
                        | DbError::Newer { .. }
                        | DbError::Foreign(_)
                );
                match self.question {
                    Some(question) => self.ask(question.cause, can_restore),
                    None => Step::Quit,
                }
            }
            Event::SetAside(Ok(())) => {
                self.restored = None;
                Step::Open
            }
            Event::Looked(Err(error)) | Event::Opened(Err(error)) | Event::SetAside(Err(error)) => {
                Step::Fail(error)
            }
        }
    }

    /// What follows the check of both files. A `user.db` that is damaged or of something else is only asked about, as
    /// after `open`: whatever the user answers, the new `user.db` gets a new library.
    fn checked(&mut self, library: &Result<(), DbError>, user: &Result<(), DbError>) -> Step {
        match (library, user) {
            // `open` refuses a newer file, so what the check found in the other one leads to nothing here.
            (Err(DbError::Newer { .. }), _) | (_, Err(DbError::Newer { .. })) => Step::Open,
            (_, Err(DbError::Damaged(_) | DbError::Foreign(_))) => {
                self.note = Note::Remove;
                self.ask(Cause::Damaged, self.backups > 0)
            }
            (Err(DbError::Damaged(_)), _) => {
                self.note = Note::Remove;
                Step::SetLibraryAside
            }
            // Something could not be read all the same, so the library is rebuilt, once.
            (Ok(()), Ok(())) if !self.marks.rebuilt => {
                self.note = Note::Write;
                Step::SetLibraryAside
            }
            (Ok(()), Ok(())) => {
                tracing::warn!("the databases are sound, and the library was rebuilt before");
                Step::Open
            }
            _ => Step::Open,
        }
    }

    fn ask(&mut self, cause: Cause, can_restore: bool) -> Step {
        let question = Question { cause, can_restore };
        self.question = Some(question);
        Step::Ask(question)
    }

    fn answered(&self, answer: Answer) -> Step {
        let Some(question) = self.question else {
            return Step::Quit;
        };
        match answer {
            Answer::Restore if question.can_restore => Step::Restore,
            Answer::Restore => Step::Ask(question),
            // `set_aside` also removes what a failed restore has left, which the next `open` would put in place.
            Answer::StartEmpty if question.cause == Cause::Damaged || self.restore_failed => {
                Step::SetAside
            }
            Answer::StartEmpty => Step::Open,
            Answer::Quit => Step::Quit,
        }
    }
}

/// The open databases, and which backup took the place of `user.db`: its number and date are to be told to the user.
pub struct Opened {
    /// Both databases. Only the threads that write to them may get a clone (ADR-0074).
    pub databases: Arc<Databases>,
    /// The backup that was restored, if one was.
    pub restored: Option<Backup>,
}

/// Runs [`Startup`] over the real files inside `data`. `ask` may block. `None`: the user quits.
///
/// # Errors
/// What stops the databases from being opened and is not a question for the user, such as a full disk or a file of a
/// newer Koma.
pub fn open_databases(
    data: &DataFolder,
    ask: &mut dyn FnMut(Question) -> Answer,
) -> Result<Option<Opened>, DbError> {
    open_databases_in(data.path(), ask)
}

/// Runs [`Startup`] over the real files in `folder`; the caller must already hold [`DataFolder`].
///
/// # Errors
/// What stops the databases from being opened and is not a question for the user, such as a full disk or a file of a
/// newer Koma.
pub fn open_databases_in(
    folder: &Path,
    ask: &mut dyn FnMut(Question) -> Answer,
) -> Result<Option<Opened>, DbError> {
    let mut startup = Startup::new(marks(folder));
    let mut step = Step::Look;
    let mut opened = None;
    loop {
        let event = match step {
            Step::Look => Event::Looked(look_at_user(folder)),
            Step::Open => Event::Opened(Databases::open(folder).map(|databases| {
                // Bound first, as in `run`: the coverage gate.
                let (library_state, user_state) =
                    (databases.library_state(), databases.user_state());
                tracing::info!(?library_state, ?user_state, "databases open");
                opened = Some(databases);
            })),
            Step::Check => {
                let checked = check_files(folder);
                // Only for the log: the machine looks at each file.
                let _ = is_sound(&checked);
                let [(_, library), (_, user)] = checked;
                Event::Checked { library, user }
            }
            Step::SetLibraryAside => {
                Event::LibrarySetAside(set_aside(folder, DbFile::Library).inspect_err(|error| {
                    tracing::warn!(%error, "cannot set library.db aside");
                }))
            }
            Step::Ask(question) => {
                let answer = ask(question);
                tracing::info!(?question, ?answer, "asked about user.db");
                Event::Answered(answer)
            }
            Step::Restore => Event::Restored(restore_backup(folder).inspect(|backup| {
                tracing::info!(number = backup.number, made = ?backup.made, "restored a backup");
            })),
            Step::SetAside => Event::SetAside(set_aside(folder, DbFile::User)),
            Step::Run(restored) => {
                damage::opened(folder, startup.note());
                return Ok(opened.map(|databases| Opened {
                    databases: Arc::new(databases),
                    restored,
                }));
            }
            Step::Quit => return Ok(None),
            Step::Fail(error) => return Err(error),
        };
        step = startup.next(event);
    }
}

#[cfg(test)]
mod tests;
