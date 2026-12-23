//! Tabs and the stack of pages: what is shown, what slides in or out, and what Back does.
//!
//! The module holds no clock: the caller runs each page's animation and reports its end with
//! [`Navigation::settled`]. Each page keeps its [`PageId`] while it is covered, so its scope of the focus engine, its
//! saved focus and its scroll position stay its own.
#![forbid(unsafe_code)]

/// A tab of the top bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// The featured title and the rows.
    Home,
    /// All films.
    Films,
    /// All shows.
    Shows,
    /// Sources and folders.
    Files,
}

/// What a page shows. The keys are the library's names for a title or folder and mean nothing here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// The first page of a tab.
    Tab(Tab),
    /// The details of a film.
    Film(String),
    /// The details of a show.
    Show(String),
    /// The content of a source or folder.
    Folder(String),
    /// Manage library.
    Library,
    /// Search.
    Search,
    /// Settings.
    Settings,
}

/// The name of a page, never used twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageId(pub u32);

/// Where a page is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// On its way in.
    Entering,
    /// The current page, at rest.
    Shown,
    /// Below a pushed page.
    Covered,
    /// On its way out; the page is removed when its animation ends.
    Leaving,
}

/// How a page comes and goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    /// Slides in from the right, and out to the right.
    Slide,
    /// Fades in over the pages of the old tab. A page that leaves this way stays in place, opaque, until the new one
    /// covers it.
    Fade,
}

/// A page of the stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// The page's name.
    pub id: PageId,
    /// What the page shows.
    pub route: Route,
    /// Where the page is in its life.
    pub phase: Phase,
    /// How the page moves while it enters or leaves.
    pub transition: Transition,
    /// Its way in has ended once.
    arrived: bool,
}

/// The current tab and its pages.
#[derive(Debug)]
pub struct Navigation {
    tab: Tab,
    /// From the bottom to the top. One page at least is not leaving; the last of those is the current one.
    pages: Vec<Page>,
    next: u32,
}

impl Navigation {
    /// The first page of a tab, shown without an animation.
    #[must_use]
    pub fn new(tab: Tab) -> Self {
        let page = Page {
            id: PageId(0),
            route: Route::Tab(tab),
            phase: Phase::Shown,
            transition: Transition::Fade,
            arrived: true,
        };
        Self {
            tab,
            pages: vec![page],
            next: 1,
        }
    }

    /// Opens a page above the current one. `false` when the current page has this route already.
    pub fn push(&mut self, route: Route) -> bool {
        let top = self.top();
        if self.pages[top].route == route {
            return false;
        }
        self.pages[top].phase = Phase::Covered;
        self.add(route, Transition::Slide);
        true
    }

    /// Closes the current page. `false` when it is the first page of the tab, which stays.
    pub fn pop(&mut self) -> bool {
        let top = self.top();
        let Some(below) = last_staying(&self.pages[..top]) else {
            return false;
        };
        self.pages[top].phase = Phase::Leaving;
        let below = &mut self.pages[below];
        below.phase = if below.arrived {
            Phase::Shown
        } else {
            Phase::Entering
        };
        true
    }

    /// Opens a tab at its first page, in place of all pages. On the first page of the same tab nothing happens. Returns
    /// the pages that are gone at once, because they could not be seen, for the focus engine to forget.
    pub fn switch_tab(&mut self, tab: Tab) -> Vec<PageId> {
        if tab == self.tab && self.at_first_page() {
            return Vec::new();
        }
        self.tab = tab;
        let seen: Vec<bool> = (0..self.pages.len()).map(|i| self.is_seen(i)).collect();
        let mut seen = seen.into_iter();
        let gone = self.pages.extract_if(.., |_| seen.next() == Some(false));
        let gone = gone.map(|page| page.id).collect();
        for page in &mut self.pages {
            if page.phase != Phase::Leaving {
                page.phase = Phase::Leaving;
                page.transition = Transition::Fade;
            }
        }
        self.add(Route::Tab(tab), Transition::Fade);
        gone
    }

    /// The animation of a page has ended. A caller that starts another animation for the page, because its phase has
    /// changed, reports only the end of the new one. A page that is leaving with [`Transition::Fade`] has no animation of
    /// its own: the end of the slide or fade that the tab switch interrupted must not be reported for it, because that
    /// would remove the page before the new one covers it. Unknown pages are ignored. Returns the pages that are gone,
    /// for the focus engine to forget.
    pub fn settled(&mut self, page: PageId) -> Vec<PageId> {
        let Some(index) = self.index(page) else {
            return Vec::new();
        };
        let page = &mut self.pages[index];
        if page.phase == Phase::Leaving {
            return vec![self.pages.remove(index).id];
        }
        page.arrived = true;
        if page.phase == Phase::Entering {
            page.phase = Phase::Shown;
        }
        // A page that faded in is opaque now and covers what is left of the old tab.
        let covered = if page.transition == Transition::Fade {
            index
        } else {
            0
        };
        self.pages.drain(..covered).map(|page| page.id).collect()
    }

    /// The pages that exist, from the bottom to the top, with those on their way out.
    #[must_use]
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// The page that has the focus and that Back closes.
    #[must_use]
    pub fn current(&self) -> &Page {
        &self.pages[self.top()]
    }

    /// The current tab.
    #[must_use]
    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Whether the current page is the tab's first: then the tab shows its dot and there is no back button.
    #[must_use]
    pub fn at_first_page(&self) -> bool {
        last_staying(&self.pages[..self.top()]).is_none()
    }

    /// Whether any of the page can be seen. A covered page can while the page above it moves.
    #[must_use]
    pub fn is_visible(&self, page: PageId) -> bool {
        self.index(page).is_some_and(|index| self.is_seen(index))
    }

    fn is_seen(&self, index: usize) -> bool {
        self.pages[index].phase != Phase::Covered
            || self
                .pages
                .get(index + 1)
                .is_some_and(|above| above.phase == Phase::Leaving || !above.arrived)
    }

    fn index(&self, page: PageId) -> Option<usize> {
        self.pages.iter().position(|other| other.id == page)
    }

    fn top(&self) -> usize {
        #[allow(clippy::expect_used)]
        // the first page cannot be popped, and a new tab adds its page
        last_staying(&self.pages).expect("invariant: one page is not leaving")
    }

    fn add(&mut self, route: Route, transition: Transition) {
        self.pages.push(Page {
            id: PageId(self.next),
            route,
            phase: Phase::Entering,
            transition,
            arrived: false,
        });
        self.next += 1;
    }
}

/// The topmost page that is not on its way out.
fn last_staying(pages: &[Page]) -> Option<usize> {
    pages.iter().rposition(|page| page.phase != Phase::Leaving)
}

#[cfg(test)]
mod tests {
    use super::Phase::{Covered, Entering, Leaving, Shown};
    use super::Transition::{Fade, Slide};
    use super::*;

    fn film(key: &str) -> Route {
        Route::Film(key.to_owned())
    }

    /// The id, phase and transition of each page.
    fn state(navigation: &Navigation) -> Vec<(u32, Phase, Transition)> {
        let pages = navigation.pages().iter();
        pages
            .map(|page| (page.id.0, page.phase, page.transition))
            .collect()
    }

    fn visible(navigation: &Navigation) -> Vec<u32> {
        let ids = navigation.pages().iter().map(|page| page.id);
        ids.filter(|id| navigation.is_visible(*id))
            .map(|id| id.0)
            .collect()
    }

    /// Home with one page pushed and settled for each key.
    fn stack(keys: &[&str]) -> Navigation {
        let mut navigation = Navigation::new(Tab::Home);
        for key in keys {
            assert!(navigation.push(film(key)));
            let id = navigation.current().id;
            navigation.settled(id);
        }
        navigation
    }

    #[test]
    fn it_starts_at_the_first_page_of_a_tab() {
        let navigation = Navigation::new(Tab::Shows);
        assert_eq!(state(&navigation), [(0, Shown, Fade)]);
        assert_eq!(navigation.current().route, Route::Tab(Tab::Shows));
        assert_eq!(navigation.tab(), Tab::Shows);
        assert!(navigation.at_first_page());
    }

    #[test]
    fn push_covers_and_pop_uncovers() {
        let mut navigation = Navigation::new(Tab::Home);
        assert!(navigation.push(film("a")));
        assert_eq!(
            state(&navigation),
            [(0, Covered, Fade), (1, Entering, Slide)]
        );
        assert_eq!(navigation.current().route, film("a"));
        assert!(!navigation.at_first_page());
        assert_eq!(
            navigation.settled(PageId(1)),
            [],
            "it covers the page below"
        );
        assert_eq!(state(&navigation), [(0, Covered, Fade), (1, Shown, Slide)]);

        assert!(navigation.pop());
        assert_eq!(state(&navigation), [(0, Shown, Fade), (1, Leaving, Slide)]);
        assert_eq!(navigation.current().id, PageId(0));
        assert!(navigation.at_first_page());
        assert_eq!(navigation.settled(PageId(1)), [PageId(1)]);
        assert_eq!(state(&navigation), [(0, Shown, Fade)]);
    }

    #[test]
    fn a_covered_page_is_visible_only_while_the_one_above_moves() {
        let mut navigation = Navigation::new(Tab::Home);
        navigation.push(film("a"));
        assert_eq!(visible(&navigation), [0, 1]);
        navigation.settled(PageId(1));
        assert_eq!(visible(&navigation), [1]);
        navigation.push(film("b"));
        assert_eq!(
            visible(&navigation),
            [1, 2],
            "what is far below stays hidden"
        );
        navigation.settled(PageId(2));
        assert_eq!(visible(&navigation), [2]);
        navigation.pop();
        assert_eq!(visible(&navigation), [1, 2]);
        assert!(!navigation.is_visible(PageId(9)));
    }

    #[test]
    fn a_page_stays_visible_below_one_that_was_covered_on_its_way_in() {
        let mut navigation = Navigation::new(Tab::Home);
        navigation.push(film("a"));
        navigation.push(film("b"));
        assert_eq!(state(&navigation)[1], (1, Covered, Slide));
        assert_eq!(visible(&navigation), [0, 1, 2]);
        navigation.settled(PageId(1));
        assert_eq!(
            state(&navigation)[1],
            (1, Covered, Slide),
            "it is still covered"
        );
        assert_eq!(visible(&navigation), [1, 2]);
    }

    #[test]
    fn a_page_below_one_on_its_way_out_is_visible_when_covered_again() {
        let mut navigation = stack(&["a"]);
        navigation.pop();
        navigation.push(film("b"));
        assert_eq!(
            state(&navigation),
            [
                (0, Covered, Fade),
                (1, Leaving, Slide),
                (2, Entering, Slide)
            ]
        );
        navigation.settled(PageId(2));
        assert_eq!(visible(&navigation), [0, 1, 2]);
        navigation.settled(PageId(1));
        assert_eq!(visible(&navigation), [2]);
        assert!(navigation.pop());
        assert_eq!(navigation.current().id, PageId(0));
    }

    #[test]
    fn pop_during_push() {
        let mut navigation = Navigation::new(Tab::Home);
        navigation.push(film("a"));
        assert!(navigation.pop());
        assert_eq!(state(&navigation), [(0, Shown, Fade), (1, Leaving, Slide)]);
        navigation.settled(PageId(1));
        assert_eq!(state(&navigation), [(0, Shown, Fade)]);
    }

    #[test]
    fn a_page_uncovered_on_its_way_in_goes_on_entering() {
        let mut navigation = Navigation::new(Tab::Home);
        navigation.push(film("a"));
        navigation.push(film("b"));
        navigation.pop();
        assert_eq!(state(&navigation)[1], (1, Entering, Slide));
        navigation.settled(PageId(1));
        assert_eq!(state(&navigation)[1], (1, Shown, Slide));
    }

    #[test]
    fn two_pops_during_one_exit_close_two_pages() {
        let mut navigation = stack(&["a", "b"]);
        assert!(navigation.pop());
        assert!(navigation.pop());
        assert_eq!(
            state(&navigation),
            [(0, Shown, Fade), (1, Leaving, Slide), (2, Leaving, Slide)]
        );
        navigation.settled(PageId(2));
        navigation.settled(PageId(1));
        assert_eq!(state(&navigation), [(0, Shown, Fade)]);
    }

    #[test]
    fn the_first_page_cannot_be_popped() {
        let mut navigation = stack(&["a"]);
        assert!(navigation.pop());
        assert!(!navigation.pop());
        assert_eq!(navigation.current().phase, Shown);
    }

    #[test]
    fn pushing_the_top_route_again_does_nothing() {
        let mut navigation = stack(&["a"]);
        assert!(!navigation.push(film("a")));
        assert_eq!(navigation.pages().len(), 2);
        assert!(navigation.push(film("b")));
        assert!(navigation.push(film("a")), "only the top route counts");
    }

    #[test]
    fn an_unknown_page_is_ignored() {
        let mut navigation = stack(&["a"]);
        let before = state(&navigation);
        assert_eq!(navigation.settled(PageId(9)), []);
        assert_eq!(state(&navigation), before);
    }

    #[test]
    fn a_tab_switch_fades_over_the_visible_page_and_drops_the_rest() {
        let mut navigation = stack(&["a"]);
        assert_eq!(navigation.switch_tab(Tab::Films), [PageId(0)]);
        assert_eq!(
            state(&navigation),
            [(1, Leaving, Fade), (2, Entering, Fade)]
        );
        assert_eq!(navigation.tab(), Tab::Films);
        assert_eq!(navigation.current().route, Route::Tab(Tab::Films));
        assert!(navigation.at_first_page());
        assert!(!navigation.pop());
        assert_eq!(navigation.settled(PageId(2)), [PageId(1)]);
        assert_eq!(state(&navigation), [(2, Shown, Fade)]);
    }

    #[test]
    fn the_current_tab_returns_to_its_first_page() {
        let mut navigation = stack(&["a"]);
        navigation.switch_tab(Tab::Home);
        assert_eq!(
            state(&navigation),
            [(1, Leaving, Fade), (2, Entering, Fade)]
        );
        navigation.settled(PageId(2));
        assert_eq!(navigation.switch_tab(Tab::Home), []);
        assert_eq!(
            state(&navigation),
            [(2, Shown, Fade)],
            "it is there already"
        );
    }

    #[test]
    fn a_tab_switch_during_a_push_keeps_both_pages_until_the_new_one_covers_them() {
        let mut navigation = Navigation::new(Tab::Home);
        navigation.push(film("a"));
        assert_eq!(navigation.switch_tab(Tab::Files), []);
        assert_eq!(
            state(&navigation),
            [(0, Leaving, Fade), (1, Leaving, Fade), (2, Entering, Fade)]
        );
        assert_eq!(navigation.settled(PageId(2)), [PageId(0), PageId(1)]);
        assert_eq!(state(&navigation), [(2, Shown, Fade)]);
    }

    #[test]
    fn a_tab_switch_during_a_pop_lets_the_page_slide_out() {
        let mut navigation = stack(&["a"]);
        navigation.pop();
        navigation.switch_tab(Tab::Files);
        assert_eq!(
            state(&navigation),
            [(0, Leaving, Fade), (1, Leaving, Slide), (2, Entering, Fade)]
        );
    }

    #[test]
    fn a_push_during_a_tab_switch_still_clears_the_old_tab() {
        let mut navigation = Navigation::new(Tab::Home);
        navigation.switch_tab(Tab::Shows);
        navigation.push(film("a"));
        navigation.settled(PageId(1));
        assert_eq!(
            state(&navigation),
            [(1, Covered, Fade), (2, Entering, Slide)]
        );
    }
}
