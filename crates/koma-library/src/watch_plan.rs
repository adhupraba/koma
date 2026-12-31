//! Which folders of a source have changed, and when they are worth a scan (D13 of the plan of step 11, pull request 7).
//! Plain state: the time is passed in, so nothing here reads a clock or waits.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use koma_core::{SourceFolder, SourceId, VPath};
use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind};

use crate::scan::is_ignored_folder;
use crate::watch::WatchAction;

/// How long a folder has to be quiet before it is scanned.
pub const SETTLE: Duration = Duration::from_secs(10);

/// How long after its first change a folder is scanned at the latest, also while it is still changing.
pub const LONGEST_DELAY: Duration = Duration::from_mins(5);

/// The most folders that wait at once. One more turns them into a scan of the whole source.
pub const MOST_FOLDERS: usize = 16;

/// The first and the last change of what waits.
#[derive(Clone, Copy)]
struct Changes {
    first: Instant,
    last: Instant,
}

impl Changes {
    fn at(now: Instant) -> Changes {
        Changes {
            first: now,
            last: now,
        }
    }

    /// The earliest first and the latest last change of the two.
    fn joined(self, other: Changes) -> Changes {
        Changes {
            first: self.first.min(other.first),
            last: self.last.max(other.last),
        }
    }

    fn due(self, settle: Duration) -> Instant {
        (self.last + settle).min(self.first + LONGEST_DELAY)
    }
}

/// What waits to be scanned.
enum Waiting {
    /// Folders of which none lies in another, by their paths.
    Folders(BTreeMap<String, (VPath, Changes)>),
    /// The whole source.
    Whole(Changes),
}

/// Collects the changes of one source until they are worth a scan (D13).
pub struct WatchPlan {
    source: SourceId,
    root: PathBuf,
    left_out: BTreeMap<String, VPath>,
    settle: Duration,
    waiting: Waiting,
}

impl WatchPlan {
    /// A plan with nothing waiting, for `source` at `root`. Changes in folders that `left_out` leaves out are ignored.
    #[must_use]
    pub fn new(source: SourceId, root: PathBuf, left_out: Vec<SourceFolder>) -> WatchPlan {
        Self::with_settle(source, root, left_out, SETTLE)
    }

    /// A plan using a custom quiet time before scanning changed folders (still capped by [`LONGEST_DELAY`]).
    #[must_use]
    pub fn with_settle(
        source: SourceId,
        root: PathBuf,
        left_out: Vec<SourceFolder>,
        settle: Duration,
    ) -> WatchPlan {
        WatchPlan {
            source,
            root,
            left_out: excluded(source, left_out),
            settle,
            waiting: Waiting::Folders(BTreeMap::new()),
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn set_root(&mut self, root: PathBuf) {
        self.root = root;
    }

    /// Takes new left-out folders. What was chosen differently has to be looked at, so the whole source waits then.
    pub(crate) fn set_left_out(&mut self, left_out: Vec<SourceFolder>, now: Instant) {
        let next = excluded(self.source, left_out);
        if self.left_out != next {
            self.left_out = next;
            self.push_all(now);
        }
    }

    /// Takes in one event of `notify`.
    pub fn push_event(&mut self, event: &Event, now: Instant) {
        if !is_change(event) {
            return;
        }
        if event.need_rescan() || matches!(event.kind, EventKind::Other) || event.paths.is_empty() {
            self.push_all(now);
            return;
        }
        for path in &event.paths {
            self.push_path(path, now);
        }
    }

    fn push_path(&mut self, path: &Path, now: Instant) {
        let Ok(relative) = path.strip_prefix(&self.root) else {
            self.push_all(now);
            return;
        };
        let mut components = Vec::new();
        for component in relative.components() {
            let Component::Normal(name) = component else {
                self.push_all(now);
                return;
            };
            let Some(text) = name.to_str() else {
                self.push_all(now);
                return;
            };
            components.push(text);
        }
        if components.iter().any(|name| is_ignored_folder(name)) {
            return;
        }
        // The root itself, or something directly in it.
        if components.len() < 2 {
            self.push_all(now);
            return;
        }
        let parent = components[..components.len() - 1].join("/");
        let Ok(folder) = VPath::new(self.source, parent) else {
            self.push_all(now);
            return;
        };
        if self.left_out.values().any(|left| folder.is_in(left)) {
            return;
        }
        self.push_folder(folder, Changes::at(now));
    }

    fn push_folder(&mut self, folder: VPath, mut changes: Changes) {
        let folders = match &mut self.waiting {
            Waiting::Whole(whole) => {
                *whole = whole.joined(changes);
                return;
            }
            Waiting::Folders(folders) => folders,
        };
        if let Some((_, around)) = folders.values_mut().find(|(path, _)| folder.is_in(path)) {
            *around = around.joined(changes);
            return;
        }
        folders.retain(|_, (path, inside)| {
            let kept = !path.is_in(&folder);
            if !kept {
                changes = changes.joined(*inside);
            }
            kept
        });
        folders.insert(folder.path().to_owned(), (folder, changes));
        if folders.len() > MOST_FOLDERS {
            let all = folders
                .values()
                .fold(changes, |all, (_, one)| all.joined(*one));
            self.waiting = Waiting::Whole(all);
        }
    }

    /// Lets the whole source wait: events were lost, or what changed cannot be told.
    pub fn push_all(&mut self, now: Instant) {
        let now = Changes::at(now);
        let all = match &self.waiting {
            Waiting::Whole(whole) => whole.joined(now),
            Waiting::Folders(folders) => {
                folders.values().fold(now, |all, (_, one)| all.joined(*one))
            }
        };
        self.waiting = Waiting::Whole(all);
    }

    /// What is worth a scan at `now`, which is taken out of the plan.
    pub fn take_due(&mut self, now: Instant) -> Option<WatchAction> {
        let settle = self.settle;
        match &mut self.waiting {
            Waiting::Whole(whole) => {
                if whole.due(settle) > now {
                    return None;
                }
                self.waiting = Waiting::Folders(BTreeMap::new());
                Some(WatchAction::FullRescan)
            }
            Waiting::Folders(folders) => {
                let mut due = Vec::new();
                folders.retain(|_, (path, changes)| {
                    let waits = changes.due(settle) > now;
                    if !waits {
                        due.push(path.clone());
                    }
                    waits
                });
                (!due.is_empty()).then_some(WatchAction::ScanFolders(due))
            }
        }
    }

    /// When the next scan is due, if anything waits.
    #[must_use]
    pub fn next_due(&self) -> Option<Instant> {
        let settle = self.settle;
        match &self.waiting {
            Waiting::Whole(whole) => Some(whole.due(settle)),
            Waiting::Folders(folders) => folders.values().map(|(_, one)| one.due(settle)).min(),
        }
    }
}

/// Keeps only the excluded folder paths that belong to `source`, independent of order or favourites.
fn excluded(source: SourceId, folders: Vec<SourceFolder>) -> BTreeMap<String, VPath> {
    folders
        .into_iter()
        .filter(|folder| !folder.included && folder.path.source() == source)
        .map(|folder| (folder.path.path().to_owned(), folder.path))
        .collect()
}

/// Whether an event can change what a scan finds. Reading a file does not.
pub(crate) fn is_change(event: &Event) -> bool {
    event.need_rescan()
        || matches!(
            event.kind,
            EventKind::Access(AccessKind::Close(AccessMode::Write))
                | EventKind::Create(_)
                | EventKind::Modify(_)
                | EventKind::Remove(_)
                | EventKind::Any
                | EventKind::Other
        )
}

#[cfg(test)]
mod tests {
    use notify::event::{CreateKind, EventAttributes, Flag, ModifyKind, RemoveKind};

    use super::*;

    const SRC: SourceId = SourceId(7);

    fn plan() -> WatchPlan {
        WatchPlan::new(SRC, PathBuf::from("/media"), Vec::new())
    }

    fn vpath(path: &str) -> VPath {
        VPath::new(SRC, path).unwrap()
    }

    // As `take_due` gives it.
    #[allow(clippy::unnecessary_wraps)]
    fn folders(paths: &[&str]) -> Option<WatchAction> {
        Some(WatchAction::ScanFolders(
            paths.iter().map(|path| vpath(path)).collect(),
        ))
    }

    fn left_out(path: &str) -> SourceFolder {
        SourceFolder {
            path: vpath(path),
            included: false,
            favourite: false,
        }
    }

    fn event(kind: EventKind, paths: &[&str]) -> Event {
        Event {
            kind,
            paths: paths.iter().map(PathBuf::from).collect(),
            attrs: EventAttributes::default(),
        }
    }

    fn created(plan: &mut WatchPlan, path: &str, now: Instant) {
        let path = format!("/media/{path}");
        plan.push_event(
            &event(EventKind::Create(CreateKind::File), &[path.as_str()]),
            now,
        );
    }

    /// Times of a test: `at(0)` is its start, the other numbers are seconds after it.
    fn clock() -> impl Fn(u64) -> Instant {
        let start = Instant::now();
        move |seconds| start + Duration::from_secs(seconds)
    }

    fn just_before(time: Instant) -> Instant {
        time.checked_sub(Duration::from_millis(1)).unwrap()
    }

    fn waiting_folders(plan: &WatchPlan) -> usize {
        match &plan.waiting {
            Waiting::Folders(folders) => folders.len(),
            Waiting::Whole(_) => 0,
        }
    }

    #[test]
    fn a_folder_is_due_when_quiet() {
        let at = clock();
        let mut plan = plan();
        assert_eq!(plan.next_due(), None);
        created(&mut plan, "Films/a.mkv", at(0));
        assert_eq!(plan.next_due(), Some(at(10)));
        assert_eq!(plan.take_due(just_before(at(10))), None);
        assert_eq!(plan.take_due(at(10)), folders(&["Films"]));
        assert_eq!(plan.next_due(), None);
        assert_eq!(plan.take_due(at(20)), None);
        // Another change starts the quiet time again.
        created(&mut plan, "Films/a.mkv", at(30));
        created(&mut plan, "Films/b.mkv", at(35));
        assert_eq!(plan.next_due(), Some(at(45)));
    }

    #[test]
    fn a_long_copy_is_scanned_every_five_minutes() {
        let at = clock();
        let mut plan = plan();
        let mut scanned = Vec::new();
        for second in (0..=700).step_by(5) {
            if plan.take_due(at(second)).is_some() {
                scanned.push(second);
            }
            created(&mut plan, "Films/long.mkv", at(second));
        }
        assert_eq!(scanned, [300, 600]);
    }

    #[test]
    fn a_quiet_folder_does_not_wait_for_a_busy_one() {
        let at = clock();
        let mut plan = plan();
        created(&mut plan, "Alpha/a.mkv", at(0));
        created(&mut plan, "Zeta/z.mkv", at(1));
        created(&mut plan, "Alpha/a.mkv", at(8));
        assert_eq!(plan.next_due(), Some(at(11)));
        assert_eq!(plan.take_due(at(11)), folders(&["Zeta"]));
        assert_eq!(plan.next_due(), Some(at(18)));
        assert_eq!(plan.take_due(at(18)), folders(&["Alpha"]));
    }

    #[test]
    fn a_folder_joins_its_parent() {
        let at = clock();
        // The folder inside comes second.
        let mut first = plan();
        created(&mut first, "Shows/Signal/a.mkv", at(0));
        created(&mut first, "Shows/Signal/Season 1/b.mkv", at(4));
        assert_eq!(first.take_due(at(10)), None);
        assert_eq!(first.take_due(at(14)), folders(&["Shows/Signal"]));
        assert_eq!(first.next_due(), None);
        // The folder around comes second, with an older time than one inside, as two threads may give them.
        let mut second = plan();
        created(&mut second, "Shows/Signal/Season 2/b.mkv", at(6));
        created(&mut second, "Shows/Signal/Season 1/b.mkv", at(1));
        created(&mut second, "Shows/Signal/a.mkv", at(4));
        assert_eq!(second.next_due(), Some(at(16)));
        assert_eq!(second.take_due(at(16)), folders(&["Shows/Signal"]));
        assert_eq!(second.next_due(), None);
        // The earliest first change stays, so the five minutes do not start again.
        for (early, late) in [
            ("Shows/Signal/Season 1/a.mkv", "Shows/Signal/b.mkv"),
            ("Shows/Signal/a.mkv", "Shows/Signal/Season 1/b.mkv"),
        ] {
            let mut third = plan();
            created(&mut third, early, at(0));
            created(&mut third, late, at(299));
            assert_eq!(third.next_due(), Some(at(300)), "{late}");
        }
    }

    #[test]
    fn a_sibling_with_a_longer_name_does_not_join() {
        let at = clock();
        for pair in [
            ["Show/a.mkv", "Show 2/a.mkv"],
            ["Show 2/a.mkv", "Show/a.mkv"],
        ] {
            let mut plan = plan();
            for path in pair {
                created(&mut plan, path, at(0));
            }
            assert_eq!(plan.take_due(at(10)), folders(&["Show", "Show 2"]));
        }
    }

    #[test]
    fn many_folders_become_one_scan() {
        let at = clock();
        let mut sixteen = plan();
        for number in (0..16).rev() {
            created(&mut sixteen, &format!("F{number:02}/a.mkv"), at(0));
        }
        // A folder inside a waiting one is no further folder.
        created(&mut sixteen, "F03/Sub/a.mkv", at(0));
        assert!(matches!(
            sixteen.take_due(at(10)),
            Some(WatchAction::ScanFolders(ref all)) if all.len() == 16
        ));

        let mut seventeen = plan();
        created(&mut seventeen, "F00/a.mkv", at(0));
        for number in 1..17 {
            created(&mut seventeen, &format!("F{number:02}/a.mkv"), at(299));
        }
        // The five minutes of the oldest folder hold for all.
        assert_eq!(seventeen.next_due(), Some(at(300)));
        assert_eq!(seventeen.take_due(just_before(at(300))), None);
        assert_eq!(seventeen.take_due(at(300)), Some(WatchAction::FullRescan));
        // And folders are collected again.
        created(&mut seventeen, "F00/a.mkv", at(301));
        assert_eq!(seventeen.take_due(at(311)), folders(&["F00"]));
    }

    #[test]
    fn a_hundred_thousand_events_keep_sixteen_folders() {
        let start = Instant::now();
        let mut plan = plan();
        for number in 0..100_000_u64 {
            created(
                &mut plan,
                &format!("F{}/a.mkv", number % 5_000),
                start + Duration::from_micros(number),
            );
            assert!(waiting_folders(&plan) <= MOST_FOLDERS);
        }
        let later = start + LONGEST_DELAY;
        assert_eq!(plan.take_due(later), Some(WatchAction::FullRescan));
        assert_eq!(plan.take_due(later), None);
    }

    #[test]
    fn the_whole_source_takes_in_what_waits_and_what_comes() {
        let at = clock();
        let mut plan = plan();
        created(&mut plan, "Films/a.mkv", at(0));
        plan.push_all(at(295));
        assert_eq!(plan.next_due(), Some(at(300)));
        plan.push_all(at(296));
        assert_eq!(plan.take_due(at(300)), Some(WatchAction::FullRescan));
        plan.push_all(at(400));
        created(&mut plan, "Films/a.mkv", at(405));
        assert_eq!(plan.next_due(), Some(at(415)));
        plan.push_all(at(408));
        assert_eq!(plan.next_due(), Some(at(418)));
    }

    #[test]
    fn reading_a_file_is_no_change() {
        let at = clock();
        let mut plan = plan();
        for access in [
            AccessKind::Open(AccessMode::Any),
            AccessKind::Read,
            AccessKind::Close(AccessMode::Read),
        ] {
            plan.push_event(
                &event(EventKind::Access(access), &["/media/Films/a.mkv"]),
                at(0),
            );
        }
        assert_eq!(plan.next_due(), None);
        for kind in [
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Modify(ModifyKind::Any),
            EventKind::Remove(RemoveKind::File),
            EventKind::Any,
        ] {
            plan.push_event(&event(kind, &["/media/Films/a.mkv"]), at(0));
            assert_eq!(plan.take_due(at(10)), folders(&["Films"]), "{kind:?}");
        }
    }

    #[test]
    fn lost_events_ask_for_the_whole_source() {
        let at = clock();
        let flagged = event(EventKind::Access(AccessKind::Read), &["/media/Films/a.mkv"])
            .set_flag(Flag::Rescan);
        for case in [
            flagged,
            event(EventKind::Other, &["/media/Films/a.mkv"]),
            event(EventKind::Modify(ModifyKind::Any), &[]),
        ] {
            let mut plan = plan();
            plan.push_event(&case, at(0));
            assert_eq!(
                plan.take_due(at(10)),
                Some(WatchAction::FullRescan),
                "{case:?}"
            );
        }
    }

    #[test]
    fn each_path_gives_its_folder_or_the_whole_source() {
        let at = clock();
        let mut plan = WatchPlan::new(SRC, PathBuf::from("/media"), vec![left_out("Excluded")]);
        plan.push_event(
            &event(
                EventKind::Create(CreateKind::File),
                &[
                    "/media/Shows 2/ep1.mkv",
                    "/media/Shows/Season 1/ep1.mkv",
                    "/media/Shows/ep0.mkv",
                    "/media/.git/HEAD",
                    "/media/@eaDir/thumb.jpg",
                    "/media/Excluded/Sub/film.mkv",
                    "/media/Excluded 2/a.mkv",
                ],
            ),
            at(0),
        );
        assert_eq!(
            plan.take_due(at(10)),
            folders(&["Excluded 2", "Shows", "Shows 2"])
        );
        for path in [
            "/media",
            "/media/root.mkv",
            "/media2/Films/a.mkv",
            "/other/Films/a.mkv",
            "/media/Films/../a.mkv",
            "/media/Films/bad\0name/a.mkv",
        ] {
            plan.push_event(&event(EventKind::Any, &[path]), at(20));
            assert_eq!(
                plan.take_due(at(30)),
                Some(WatchAction::FullRescan),
                "{path:?}"
            );
        }
    }

    #[test]
    fn what_is_ignored_or_left_out_moves_no_time() {
        let at = clock();
        let mut plan = WatchPlan::new(SRC, PathBuf::from("/media"), vec![left_out("Excluded")]);
        created(&mut plan, ".hidden/a.mkv", at(0));
        created(&mut plan, "Excluded/a.mkv", at(0));
        assert_eq!(plan.next_due(), None);
        plan.push_all(at(0));
        created(&mut plan, "Films/.part", at(8));
        created(&mut plan, "Excluded/a.mkv", at(8));
        assert_eq!(plan.next_due(), Some(at(10)));
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_cannot_be_a_path_asks_for_the_whole_source() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let at = clock();
        for name in [&b"Films/\xff/a.mkv"[..], b"Films/sub\\dir/a.mkv"] {
            let mut plan = plan();
            plan.push_event(
                &Event {
                    kind: EventKind::Create(CreateKind::File),
                    paths: vec![Path::new("/media").join(OsStr::from_bytes(name))],
                    attrs: EventAttributes::default(),
                },
                at(0),
            );
            assert_eq!(plan.take_due(at(10)), Some(WatchAction::FullRescan));
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_name_that_cannot_be_a_path_asks_for_the_whole_source() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        let at = clock();
        let mut plan = plan();
        let path = Path::new("/media")
            .join("Films")
            .join(OsString::from_wide(&[0xD800]))
            .join("a.mkv");
        plan.push_event(
            &Event {
                kind: EventKind::Create(CreateKind::File),
                paths: vec![path],
                attrs: EventAttributes::default(),
            },
            at(0),
        );
        assert_eq!(plan.take_due(at(10)), Some(WatchAction::FullRescan));
    }

    #[test]
    fn changed_left_out_folders_ask_for_the_whole_source() {
        let at = clock();
        let mut plan = WatchPlan::new(SRC, PathBuf::from("/media"), vec![left_out("Excluded")]);
        plan.set_left_out(vec![left_out("Excluded")], at(0));
        assert_eq!(plan.next_due(), None);
        plan.set_left_out(vec![left_out("Films")], at(0));
        assert_eq!(plan.take_due(at(10)), Some(WatchAction::FullRescan));
        created(&mut plan, "Films/a.mkv", at(20));
        assert_eq!(plan.next_due(), None);
        created(&mut plan, "Excluded/a.mkv", at(20));
        assert_eq!(plan.take_due(at(30)), folders(&["Excluded"]));
    }

    #[test]
    fn favourites_and_folder_order_ask_for_no_scan() {
        let at = clock();
        let mut plan = WatchPlan::new(
            SRC,
            PathBuf::from("/media"),
            vec![left_out("Beta"), left_out("Alpha")],
        );
        // Toggling favourite on an included folder, toggling favourite on an excluded folder,
        // reordering excluded folders, and an excluded folder from another source ask for nothing.
        plan.set_left_out(
            vec![
                SourceFolder {
                    path: vpath("Films"),
                    included: true,
                    favourite: true,
                },
                SourceFolder {
                    path: vpath("Alpha"),
                    included: false,
                    favourite: true,
                },
                SourceFolder {
                    path: vpath("Beta"),
                    included: false,
                    favourite: false,
                },
                SourceFolder {
                    path: VPath::new(SourceId(9), "Other").unwrap(),
                    included: false,
                    favourite: false,
                },
            ],
            at(0),
        );
        assert_eq!(plan.next_due(), None);
        created(&mut plan, "Alpha/a.mkv", at(0));
        created(&mut plan, "Other/a.mkv", at(0));
        assert_eq!(plan.take_due(at(10)), folders(&["Other"]));
    }

    #[test]
    fn custom_settle_controls_quiet_time_and_respects_longest_delay() {
        let at = clock();
        let short = Duration::from_secs(2);
        let mut plan = WatchPlan::with_settle(SRC, PathBuf::from("/media"), Vec::new(), short);
        created(&mut plan, "Films/a.mkv", at(0));
        assert_eq!(plan.next_due(), Some(at(2)));
        assert_eq!(plan.take_due(just_before(at(2))), None);
        assert_eq!(plan.take_due(at(2)), folders(&["Films"]));

        // Even with a settle longer than LONGEST_DELAY, LONGEST_DELAY caps it.
        let mut capped = WatchPlan::with_settle(
            SRC,
            PathBuf::from("/media"),
            Vec::new(),
            Duration::from_mins(10),
        );
        created(&mut capped, "Films/a.mkv", at(0));
        assert_eq!(capped.next_due(), Some(at(300)));
    }
}
