//! The pages of the window over time: where each one lies, which it moves to, and when its animation has ended.
//!
//! Slint animates a page whenever its [`Place`] changes. Times are passed in, as the time since any fixed moment.
#![forbid(unsafe_code)]

use crate::focus::Scope;
use crate::nav::{Navigation, PageId, Phase, Route, Tab, Transition};
use std::time::Duration;

/// The scope of the first page. Those from zero up to it are for what stays, such as the top bar.
const FIRST_SCOPE: i32 = 10;

/// How long the pages move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timings {
    /// A page slides in or out.
    pub nav: Duration,
    /// The first page of a tab fades in.
    pub tab: Duration,
}

/// Where a page lies, or is on its way to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Right of the window.
    Ahead,
    /// In the window, but transparent.
    Clear,
    /// In the window.
    Here,
    /// A little to the left and dimmed, below the page that covers it.
    Behind,
}

/// A page as Slint draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageView {
    /// Its focus scope.
    pub scope: Scope,
    /// What it shows.
    pub route: Route,
    /// Where it lies.
    pub place: Place,
    /// Whether any of it can be seen.
    pub visible: bool,
}

/// What the module knows of a page besides its place in the stack.
#[derive(Debug)]
struct Life {
    id: PageId,
    place: Place,
    /// Its elements exist, so that it can move.
    inserted: bool,
    /// Since when it moves, and whether it fades.
    moves: Option<(Duration, Transition)>,
    /// It is scrolled below the top bar.
    scrolled: bool,
}

impl Life {
    fn new(id: PageId, place: Place) -> Self {
        Self {
            id,
            place,
            inserted: false,
            moves: None,
            scrolled: false,
        }
    }
}

/// The current tab with its pages.
#[derive(Debug)]
pub struct Pages {
    timings: Timings,
    navigation: Navigation,
    lives: Vec<Life>,
}

impl Pages {
    /// The first page of a tab, there without an animation.
    #[must_use]
    pub fn new(tab: Tab, timings: Timings) -> Self {
        let navigation = Navigation::new(tab);
        let first = Life::new(navigation.current().id, Place::Here);
        Self {
            timings,
            navigation,
            lives: vec![first],
        }
    }

    /// Changes the times, also of what moves now: with reduced motion it has ended at the next
    /// [`advance`](Self::advance).
    pub fn set_timings(&mut self, timings: Timings) {
        self.timings = timings;
    }

    /// Opens a page above the current one, unless it shows that route already.
    pub fn push(&mut self, route: Route, now: Duration) {
        self.navigation.push(route);
        self.follow(now);
    }

    /// Closes the current page. `false` when it is the first page of the tab.
    pub fn pop(&mut self, now: Duration) -> bool {
        let popped = self.navigation.pop();
        self.follow(now);
        popped
    }

    /// Opens a tab at its first page. Returns the scopes of the pages that are gone at once.
    pub fn switch_tab(&mut self, tab: Tab, now: Duration) -> Vec<Scope> {
        let gone = self.navigation.switch_tab(tab);
        self.follow(now);
        gone.into_iter().map(scope_of).collect()
    }

    /// The elements of a page exist since the last turn: it comes in.
    pub fn inserted(&mut self, scope: Scope, now: Duration) {
        if let Some(life) = self.life(scope) {
            life.inserted = true;
        }
        self.follow(now);
    }

    /// Whether a page is scrolled so far that it lies under the top bar.
    pub fn set_scrolled(&mut self, scope: Scope, scrolled: bool) {
        if let Some(life) = self.life(scope) {
            life.scrolled = scrolled;
        }
    }

    /// Ends the animations that are due. Returns the scopes of the pages that are gone.
    pub fn advance(&mut self, now: Duration) -> Vec<Scope> {
        let mut gone = Vec::new();
        for index in 0..self.lives.len() {
            let life = &self.lives[index];
            if self.end(life).is_some_and(|end| end <= now) {
                gone.extend(self.navigation.settled(life.id));
                self.lives[index].moves = None;
            }
        }
        self.follow(now);
        gone.into_iter().map(scope_of).collect()
    }

    /// When [`advance`](Self::advance) has something to do next.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        self.lives.iter().filter_map(|life| self.end(life)).min()
    }

    /// The pages from the bottom to the top.
    #[must_use]
    pub fn views(&self) -> Vec<PageView> {
        // `follow` keeps both lists in step.
        let pages = self.navigation.pages().iter().zip(&self.lives);
        let views = pages.map(|(page, life)| PageView {
            scope: scope_of(page.id),
            route: page.route.clone(),
            place: life.place,
            visible: self.navigation.is_visible(page.id),
        });
        views.collect()
    }

    /// The scope of the page that has the focus.
    #[must_use]
    pub fn current(&self) -> Scope {
        scope_of(self.navigation.current().id)
    }

    /// The current tab.
    #[must_use]
    pub fn tab(&self) -> Tab {
        self.navigation.tab()
    }

    /// Whether the current page is the first of its tab.
    #[must_use]
    pub fn at_first_page(&self) -> bool {
        self.navigation.at_first_page()
    }

    /// Whether the current page lies under the top bar.
    #[must_use]
    pub fn is_scrolled(&self) -> bool {
        let current = self.navigation.current().id;
        let mut lives = self.lives.iter();
        lives.any(|life| life.id == current && life.scrolled)
    }

    fn life(&mut self, scope: Scope) -> Option<&mut Life> {
        let mut lives = self.lives.iter_mut();
        lives.find(|life| scope_of(life.id) == scope)
    }

    fn end(&self, life: &Life) -> Option<Duration> {
        let (since, transition) = life.moves?;
        Some(
            since
                + match transition {
                    Transition::Slide => self.timings.nav,
                    Transition::Fade => self.timings.tab,
                },
        )
    }

    /// Sends each page where its phase wants it.
    fn follow(&mut self, now: Duration) {
        let pages = self.navigation.pages();
        self.lives
            .retain(|life| pages.iter().any(|page| page.id == life.id));
        for (index, page) in pages.iter().enumerate() {
            if index == self.lives.len() {
                let place = match page.transition {
                    Transition::Slide => Place::Ahead,
                    Transition::Fade => Place::Clear,
                };
                self.lives.push(Life::new(page.id, place));
            }
            let life = &mut self.lives[index];
            let leaves = page.phase == Phase::Leaving;
            let place = match (page.phase, page.transition) {
                (Phase::Entering, _) if !life.inserted => continue,
                (Phase::Entering | Phase::Shown, _) => Place::Here,
                (Phase::Covered, _) => Place::Behind,
                (Phase::Leaving, Transition::Slide) => Place::Ahead,
                // It stays as it is until the new tab covers it.
                (Phase::Leaving, Transition::Fade) => {
                    life.moves = None;
                    continue;
                }
            };
            // A page that leaves before it came in has no way to go, but still has to end.
            if place != life.place || (leaves && life.moves.is_none()) {
                let transition = if life.place == Place::Clear {
                    Transition::Fade
                } else {
                    Transition::Slide
                };
                life.place = place;
                life.moves = Some((now, transition));
            }
        }
    }
}

fn scope_of(page: PageId) -> Scope {
    let id = i32::try_from(page.0).unwrap_or(i32::MAX);
    Scope(FIRST_SCOPE.saturating_add(id))
}

#[cfg(test)]
mod tests {
    use super::Place::{Ahead, Behind, Clear, Here};
    use super::*;

    const TIMINGS: Timings = Timings {
        nav: ms(240),
        tab: ms(300),
    };
    const HOME: Scope = Scope(10);
    const NEXT: Scope = Scope(11);
    const LAST: Scope = Scope(12);

    const fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn film(key: &str) -> Route {
        Route::Film(key.to_owned())
    }

    fn places(pages: &Pages) -> Vec<(Scope, Place, bool)> {
        let views = pages.views().into_iter();
        views
            .map(|view| (view.scope, view.place, view.visible))
            .collect()
    }

    /// Home with a film above it, at rest since 240 ms.
    fn film_page() -> Pages {
        let mut pages = Pages::new(Tab::Home, TIMINGS);
        pages.push(film("a"), ms(0));
        pages.inserted(NEXT, ms(0));
        assert_eq!(pages.advance(ms(240)), []);
        pages
    }

    #[test]
    fn the_first_page_is_there_at_once() {
        let pages = Pages::new(Tab::Films, TIMINGS);
        let view = PageView {
            scope: HOME,
            route: Route::Tab(Tab::Films),
            place: Here,
            visible: true,
        };
        assert_eq!(pages.views(), [view]);
        assert_eq!((pages.current(), pages.tab()), (HOME, Tab::Films));
        assert!(pages.at_first_page());
        assert_eq!(pages.next_wake(), None);
    }

    #[test]
    fn elements_that_are_not_a_page_change_nothing() {
        let mut pages = Pages::new(Tab::Home, TIMINGS);
        pages.push(film("a"), ms(0));
        let before = pages.views();
        pages.inserted(Scope(1), ms(5));
        assert_eq!(pages.views(), before);
        assert_eq!(pages.next_wake(), Some(ms(240)));
    }

    #[test]
    fn a_pushed_page_comes_in_when_its_elements_exist() {
        let mut pages = Pages::new(Tab::Home, TIMINGS);
        pages.push(film("a"), ms(0));
        assert_eq!(places(&pages), [(HOME, Behind, true), (NEXT, Ahead, true)]);
        assert_eq!(pages.current(), NEXT);
        assert!(!pages.at_first_page());
        assert_eq!(pages.next_wake(), Some(ms(240)));
        pages.inserted(NEXT, ms(16));
        assert_eq!(places(&pages), [(HOME, Behind, true), (NEXT, Here, true)]);
        assert_eq!(pages.advance(ms(240)), []);
        assert_eq!(pages.next_wake(), Some(ms(256)));
        assert_eq!(pages.advance(ms(255)), []);
        assert!(places(&pages)[0].2, "the film still moves");
        assert_eq!(pages.advance(ms(256)), []);
        assert_eq!(places(&pages), [(HOME, Behind, false), (NEXT, Here, true)]);
        assert_eq!(pages.next_wake(), None);
    }

    #[test]
    fn a_popped_page_goes_out_and_is_gone() {
        let mut pages = film_page();
        assert!(pages.pop(ms(1000)));
        assert_eq!(places(&pages), [(HOME, Here, true), (NEXT, Ahead, true)]);
        assert_eq!(pages.advance(ms(1239)), []);
        assert_eq!(pages.advance(ms(1240)), [NEXT]);
        assert_eq!(places(&pages), [(HOME, Here, true)]);
        assert!(!pages.pop(ms(2000)));
        assert_eq!(pages.next_wake(), None);
    }

    #[test]
    fn a_page_popped_before_it_came_in_is_gone_too() {
        let mut pages = Pages::new(Tab::Home, TIMINGS);
        pages.push(film("a"), ms(0));
        pages.pop(ms(5));
        pages.inserted(NEXT, ms(10));
        assert_eq!(places(&pages)[1], (NEXT, Ahead, true));
        assert_eq!(pages.advance(ms(245)), [NEXT]);
    }

    #[test]
    fn two_pops_end_each_at_its_time() {
        let mut pages = film_page();
        pages.push(film("b"), ms(300));
        pages.inserted(LAST, ms(300));
        pages.pop(ms(400));
        pages.pop(ms(500));
        assert_eq!(pages.advance(ms(640)), [LAST]);
        assert_eq!(pages.advance(ms(740)), [NEXT]);
        assert_eq!(places(&pages), [(HOME, Here, true)]);
    }

    #[test]
    fn a_new_tab_fades_in_over_the_old_one() {
        let mut pages = film_page();
        assert_eq!(pages.switch_tab(Tab::Shows, ms(1000)), [HOME]);
        assert_eq!(places(&pages), [(NEXT, Here, true), (LAST, Clear, true)]);
        assert_eq!(pages.next_wake(), None);
        pages.inserted(LAST, ms(1010));
        assert_eq!(places(&pages), [(NEXT, Here, true), (LAST, Here, true)]);
        assert_eq!(pages.next_wake(), Some(ms(1310)));
        assert_eq!(pages.advance(ms(1310)), [NEXT]);
        assert_eq!(places(&pages), [(LAST, Here, true)]);
    }

    #[test]
    fn a_page_of_the_old_tab_stays_until_the_new_one_covers_it() {
        let mut pages = Pages::new(Tab::Home, TIMINGS);
        pages.push(film("a"), ms(0));
        pages.inserted(NEXT, ms(0));
        pages.switch_tab(Tab::Films, ms(100));
        pages.inserted(LAST, ms(100));
        assert_eq!(pages.advance(ms(399)), []);
        let old = [(HOME, Behind, true), (NEXT, Here, true)];
        assert_eq!(places(&pages)[..2], old);
        assert_eq!(pages.advance(ms(400)), [HOME, NEXT]);
    }

    #[test]
    fn the_same_route_or_tab_again_changes_nothing() {
        let mut pages = film_page();
        pages.push(film("a"), ms(1000));
        assert_eq!(pages.views().len(), 2);
        assert_eq!(pages.next_wake(), None);
        pages.pop(ms(1000));
        pages.advance(ms(1240));
        assert_eq!(pages.switch_tab(Tab::Home, ms(2000)), []);
        assert_eq!(pages.next_wake(), None);
    }

    #[test]
    fn new_timings_hold_for_what_moves() {
        let mut pages = film_page();
        pages.pop(ms(1000));
        pages.set_timings(Timings {
            nav: ms(0),
            tab: ms(0),
        });
        assert_eq!(pages.next_wake(), Some(ms(1000)));
    }

    #[test]
    fn each_page_keeps_whether_it_is_scrolled() {
        let mut pages = Pages::new(Tab::Home, TIMINGS);
        assert!(!pages.is_scrolled());
        pages.set_scrolled(HOME, true);
        assert!(pages.is_scrolled());
        pages.push(film("a"), ms(0));
        assert!(!pages.is_scrolled());
        pages.set_scrolled(NEXT, true);
        pages.set_scrolled(HOME, false);
        assert!(pages.is_scrolled());
        pages.pop(ms(0));
        assert!(!pages.is_scrolled());
        pages.set_scrolled(Scope(77), true);
        assert!(!pages.is_scrolled());
    }

    #[test]
    fn the_scopes_of_pages_never_overflow() {
        assert_eq!(scope_of(PageId(5)), Scope(15));
        assert_eq!(scope_of(PageId(u32::MAX)), Scope(i32::MAX));
    }
}
