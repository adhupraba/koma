//! Which scan is next (D19 of the plan of step 11, pull request 7). Plain state: one waiting request for each source, so
//! requests cannot pile up.

use koma_core::{SourceId, VPath};

use crate::watch::WatchAction;
use crate::watch_plan::MOST_FOLDERS;

/// What the scan thread does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanTask {
    /// Remove what has been gone for long, and what belongs to removed sources.
    CleanUp,
    /// Scan a source.
    Scan {
        /// The source.
        source: SourceId,
        /// What of it.
        action: WatchAction,
        /// Whether the user asked for it.
        by_user: bool,
        /// Whether the source was away, so the waits of its jobs are reset first (D18).
        back: bool,
    },
}

struct Request {
    source: SourceId,
    action: WatchAction,
    by_user: bool,
    back: bool,
}

/// The scans that wait, at most one for each source, in the order in which each source was first asked for.
#[derive(Default)]
pub struct ScanQueue {
    clean_up: bool,
    waiting: Vec<Request>,
}

impl ScanQueue {
    /// Asks for a scan. It joins one that waits for the same source: the whole source takes in any folders.
    pub fn ask(&mut self, source: SourceId, action: WatchAction, by_user: bool) {
        self.join(Request {
            source,
            action,
            by_user,
            back: false,
        });
    }

    /// Asks for a scan of a source that is back after it was away.
    pub fn ask_back(&mut self, source: SourceId) {
        self.join(Request {
            source,
            action: WatchAction::FullRescan,
            by_user: false,
            back: true,
        });
    }

    /// Asks for the clean-up.
    pub fn ask_clean_up(&mut self) {
        self.clean_up = true;
    }

    /// Whether a request for `source` waits.
    #[must_use]
    pub fn waits(&self, source: SourceId) -> bool {
        self.waiting.iter().any(|request| request.source == source)
    }

    /// Drops what waits for a source that was removed.
    pub fn forget(&mut self, source: SourceId) {
        self.waiting.retain(|request| request.source != source);
    }

    /// Takes what is next: the clean-up, then what the user asked for, then the oldest. A source that is not `usable` keeps
    /// its request. While a video plays only what the user asked for is given.
    pub fn next(&mut self, playing: bool, usable: impl Fn(SourceId) -> bool) -> Option<ScanTask> {
        if self.clean_up && !playing {
            self.clean_up = false;
            return Some(ScanTask::CleanUp);
        }
        let oldest = |users_only: bool| {
            self.waiting
                .iter()
                .position(|request| (request.by_user || !users_only) && usable(request.source))
        };
        let index = oldest(true).or_else(|| if playing { None } else { oldest(false) })?;
        let Request {
            source,
            action,
            by_user,
            back,
        } = self.waiting.remove(index);
        Some(ScanTask::Scan {
            source,
            action,
            by_user,
            back,
        })
    }

    fn join(&mut self, new: Request) {
        let Some(waiting) = self
            .waiting
            .iter_mut()
            .find(|request| request.source == new.source)
        else {
            self.waiting.push(new);
            return;
        };
        waiting.by_user |= new.by_user;
        waiting.back |= new.back;
        match (&mut waiting.action, new.action) {
            (WatchAction::ScanFolders(folders), WatchAction::ScanFolders(more)) => {
                for folder in more {
                    add_folder(folders, folder);
                }
                if folders.len() > MOST_FOLDERS {
                    waiting.action = WatchAction::FullRescan;
                }
            }
            _ => waiting.action = WatchAction::FullRescan,
        }
    }
}

/// Adds a folder to some of which none lies in another, and keeps it that way.
fn add_folder(folders: &mut Vec<VPath>, folder: VPath) {
    if folders.iter().any(|around| folder.is_in(around)) {
        return;
    }
    folders.retain(|inside| !inside.is_in(&folder));
    folders.push(folder);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEVEN: SourceId = SourceId(7);
    const THREE: SourceId = SourceId(3);
    const FIVE: SourceId = SourceId(5);

    fn folders(source: SourceId, paths: &[&str]) -> WatchAction {
        WatchAction::ScanFolders(
            paths
                .iter()
                .map(|path| VPath::new(source, *path).unwrap())
                .collect(),
        )
    }

    // As `next` gives it.
    #[allow(clippy::unnecessary_wraps)]
    fn scan(source: SourceId, action: WatchAction, by_user: bool) -> Option<ScanTask> {
        Some(ScanTask::Scan {
            source,
            action,
            by_user,
            back: false,
        })
    }

    fn whole(source: SourceId, by_user: bool) -> Option<ScanTask> {
        scan(source, WatchAction::FullRescan, by_user)
    }

    fn all(_: SourceId) -> bool {
        true
    }

    #[test]
    fn a_request_waits_until_it_is_taken() {
        let mut queue = ScanQueue::default();
        assert!(!queue.waits(SEVEN));
        queue.ask(SEVEN, WatchAction::FullRescan, false);
        assert!(queue.waits(SEVEN));
        assert!(!queue.waits(THREE));
        queue.next(false, all);
        assert!(!queue.waits(SEVEN));
    }

    #[test]
    fn the_clean_up_goes_first() {
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, WatchAction::FullRescan, true);
        queue.ask_clean_up();
        queue.ask_clean_up();
        assert_eq!(queue.next(false, all), Some(ScanTask::CleanUp));
        assert_eq!(queue.next(false, all), whole(SEVEN, true));
        assert_eq!(queue.next(false, all), None);
    }

    #[test]
    fn then_the_user_then_the_oldest() {
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, WatchAction::FullRescan, false);
        queue.ask(THREE, WatchAction::FullRescan, false);
        queue.ask(FIVE, WatchAction::FullRescan, true);
        // Asking again keeps the place.
        queue.ask(SEVEN, WatchAction::FullRescan, false);
        assert_eq!(queue.next(false, all), whole(FIVE, true));
        assert_eq!(queue.next(false, all), whole(SEVEN, false));
        assert_eq!(queue.next(false, all), whole(THREE, false));
        assert_eq!(queue.next(false, all), None);
    }

    #[test]
    fn a_whole_source_replaces_folders() {
        for whole_first in [true, false] {
            let mut queue = ScanQueue::default();
            let mut asked = [WatchAction::FullRescan, folders(SEVEN, &["Films"])];
            if !whole_first {
                asked.reverse();
            }
            for action in asked {
                queue.ask(SEVEN, action, false);
            }
            assert_eq!(queue.next(false, all), whole(SEVEN, false));
            assert_eq!(queue.next(false, all), None);
        }
    }

    #[test]
    fn folders_of_two_wishes_never_lie_in_each_other() {
        let mut queue = ScanQueue::default();
        queue.ask(
            SEVEN,
            folders(SEVEN, &["Shows/Signal", "Films/Noir"]),
            false,
        );
        queue.ask(
            SEVEN,
            folders(SEVEN, &["Shows", "Films/Noir/Old", "Films/Noir 2"]),
            false,
        );
        queue.ask(SEVEN, folders(SEVEN, &["Shows"]), false);
        let joined = folders(SEVEN, &["Films/Noir", "Shows", "Films/Noir 2"]);
        assert_eq!(queue.next(false, all), scan(SEVEN, joined, false));
    }

    #[test]
    fn more_than_sixteen_folders_become_the_whole_source() {
        let names: Vec<String> = (0..17).map(|number| format!("F{number}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, folders(SEVEN, &names[..15]), false);
        queue.ask(SEVEN, folders(SEVEN, &names[15..16]), false);
        assert_eq!(
            queue.next(false, all),
            scan(SEVEN, folders(SEVEN, &names[..16]), false)
        );
        queue.ask(SEVEN, folders(SEVEN, &names[..16]), false);
        queue.ask(SEVEN, folders(SEVEN, &names[16..]), false);
        assert_eq!(queue.next(false, all), whole(SEVEN, false));
    }

    #[test]
    fn a_source_that_is_away_waits_and_blocks_nobody() {
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, WatchAction::FullRescan, true);
        queue.ask(THREE, WatchAction::FullRescan, false);
        let without_seven = |source| source != SEVEN;
        assert_eq!(queue.next(false, without_seven), whole(THREE, false));
        assert_eq!(queue.next(false, without_seven), None);
        assert_eq!(queue.next(false, all), whole(SEVEN, true));
    }

    #[test]
    fn playback_holds_back_automatic_scans() {
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, WatchAction::FullRescan, false);
        queue.ask_back(FIVE);
        queue.ask_clean_up();
        queue.ask(THREE, WatchAction::FullRescan, true);
        assert_eq!(queue.next(true, all), whole(THREE, true));
        assert_eq!(queue.next(true, all), None);
        assert_eq!(queue.next(false, all), Some(ScanTask::CleanUp));
        assert_eq!(queue.next(false, all), whole(SEVEN, false));
    }

    #[test]
    fn a_wish_during_playback_makes_the_waiting_scan_the_users() {
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, folders(SEVEN, &["Films"]), false);
        assert_eq!(queue.next(true, all), None);
        queue.ask(SEVEN, WatchAction::FullRescan, true);
        // A later change does not take the mark away.
        queue.ask(SEVEN, folders(SEVEN, &["Shows"]), false);
        assert_eq!(queue.next(true, all), whole(SEVEN, true));
    }

    #[test]
    fn a_source_that_is_back_keeps_the_mark() {
        for back_first in [true, false] {
            let mut queue = ScanQueue::default();
            if back_first {
                queue.ask_back(SEVEN);
                queue.ask(SEVEN, folders(SEVEN, &["Films"]), false);
            } else {
                queue.ask(SEVEN, folders(SEVEN, &["Films"]), false);
                queue.ask_back(SEVEN);
            }
            assert_eq!(
                queue.next(false, all),
                Some(ScanTask::Scan {
                    source: SEVEN,
                    action: WatchAction::FullRescan,
                    by_user: false,
                    back: true,
                })
            );
        }
    }

    #[test]
    fn a_removed_source_is_forgotten() {
        let mut queue = ScanQueue::default();
        queue.ask(SEVEN, WatchAction::FullRescan, true);
        queue.ask_back(THREE);
        queue.forget(SEVEN);
        assert_eq!(
            queue.next(false, all),
            Some(ScanTask::Scan {
                source: THREE,
                action: WatchAction::FullRescan,
                by_user: false,
                back: true,
            })
        );
        assert_eq!(queue.next(false, all), None);
    }
}
