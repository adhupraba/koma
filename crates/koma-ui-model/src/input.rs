//! Keys and gamepad controls to commands (ADR-0013). Mouse and touch use the same commands through the components; the
//! keys of the player have a map of their own.
#![forbid(unsafe_code)]

use crate::focus::{Direction, Point};
use std::time::Duration;

/// What the user asks for, whatever the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Move the focus.
    Move(Direction),
    /// Use the focused element.
    Activate,
    /// Close the top layer or go back a page.
    Back,
    /// Open Search.
    Search,
    /// Open Settings.
    Settings,
    /// Open the menu of the focused card.
    ItemMenu,
}

/// A key that may mean a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// An arrow key.
    Arrow(Direction),
    /// Enter, also on the number pad.
    Enter,
    /// Esc.
    Escape,
    /// Backspace.
    Backspace,
    /// The Menu key.
    Menu,
    /// F10.
    F10,
    /// Tab. Slint moves the focus, except inside a shelf or grid: see [`Shell::key`](crate::shell::Shell::key).
    Tab,
    /// Tab with Shift.
    Backtab,
    /// A key that types a character.
    Character(char),
}

/// The modifier keys that are down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Ctrl; on macOS Command, as Slint reports it.
    pub control: bool,
    /// Shift.
    pub shift: bool,
    /// Alt or the system key: no command of the shell uses them.
    pub other: bool,
}

/// The command of a key, or `None` when the key is for the focused element. `editing` says that a text field has the
/// focus, which keeps the keys that edit its text.
#[must_use]
pub fn command(key: Key, modifiers: Modifiers, editing: bool) -> Option<Command> {
    let Modifiers {
        control,
        shift,
        other,
    } = modifiers;
    if key == Key::Escape {
        return Some(Command::Back);
    }
    if other {
        return None;
    }
    match (key, control, shift) {
        (Key::Arrow(Direction::Left | Direction::Right) | Key::Backspace, ..) if editing => None,
        (Key::Arrow(direction), false, false) => Some(Command::Move(direction)),
        (Key::Enter, false, false) => Some(Command::Activate),
        (Key::Backspace, false, false) => Some(Command::Back),
        (Key::Menu, false, false) | (Key::F10, false, true) => Some(Command::ItemMenu),
        (Key::Character(','), true, false) => Some(Command::Settings),
        // Some keyboard layouts have the slash on a shifted key.
        (Key::Character('/'), false, _) if !editing => Some(Command::Search),
        _ => None,
    }
}

/// What a key asks of the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerKey {
    /// Play or pause.
    Toggle,
    /// Go back 10 s.
    Back10,
    /// Go on 10 s.
    Forward10,
}

/// The player's meaning of a key, or `None` when the key has its usual one. Space and K count with Shift too, which
/// Caps Lock can look like; the arrows do not.
#[must_use]
pub fn player_key(key: Key, modifiers: Modifiers) -> Option<PlayerKey> {
    if modifiers.control || modifiers.other {
        return None;
    }
    match (key, modifiers.shift) {
        (Key::Character(' ' | 'k' | 'K'), _) => Some(PlayerKey::Toggle),
        (Key::Arrow(Direction::Left), false) => Some(PlayerKey::Back10),
        (Key::Arrow(Direction::Right), false) => Some(PlayerKey::Forward10),
        _ => None,
    }
}

/// A gamepad button that the shell uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// The lower of the four action buttons.
    A,
    /// The right one of the four action buttons.
    B,
    /// A direction of the D-pad.
    Pad(Direction),
}

/// A press of the pointer's left button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    /// Where the pointer was, in the window.
    pub place: Point,
    /// The time since any fixed moment.
    pub at: Duration,
}

impl Press {
    /// Whether the press goes on with a double click, or a longer run of clicks, that had this press before it. The
    /// limits are those by which Slint tells a double click unless the system has a time of its own.
    #[must_use]
    pub fn repeats(&self, before: &Self) -> bool {
        let (x, y) = (self.place.x - before.place.x, self.place.y - before.place.y);
        self.at.saturating_sub(before.at) < CLICK_INTERVAL && x.hypot(y) < CLICK_DISTANCE
    }
}

/// The time between the presses of a double click is shorter than this.
const CLICK_INTERVAL: Duration = Duration::from_millis(500);
/// The presses of a double click are nearer to each other than this, in logical pixels.
const CLICK_DISTANCE: f32 = 10.0;
/// How far the stick must move, of 1.0, to count as a direction.
const STICK_ON: f32 = 0.5;
/// Where a stick that counts as a direction comes to rest again: lower, so that it does not flicker at the limit.
const STICK_OFF: f32 = 0.35;
/// How much farther the stick must be on the other axis than on the one it counts for, to turn: near the diagonal it
/// keeps its direction.
const STICK_TURN: f32 = 1.25;
/// How long a direction is held before it repeats.
const REPEAT_DELAY: Duration = Duration::from_millis(400);
/// The time between two repeats.
const REPEAT_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Pad,
    Stick,
}

#[derive(Clone, Copy, Debug)]
struct Held {
    direction: Direction,
    source: Source,
    /// When it repeats next.
    next: Duration,
}

/// Turns the buttons and the stick of a gamepad into commands, with key repeat, which a gamepad does not have.
/// Times are given as the time since any fixed moment.
#[derive(Debug, Default)]
pub struct Gamepad {
    /// The latest direction that was pressed.
    held: Option<Held>,
}

impl Gamepad {
    /// A gamepad at rest.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A button was pressed.
    pub fn pressed(&mut self, button: Button, now: Duration) -> Command {
        match button {
            Button::A => Command::Activate,
            Button::B => Command::Back,
            Button::Pad(direction) => self.hold(direction, Source::Pad, now),
        }
    }

    /// A button was released.
    pub fn released(&mut self, button: Button) {
        self.held = self
            .held
            .filter(|held| held.source != Source::Pad || button != Button::Pad(held.direction));
    }

    /// The stick moved to a place from -1.0 to 1.0 on each axis, right and up being positive. The axis with the greater
    /// distance counts; near the diagonal that is the axis that counted before.
    pub fn stick(&mut self, x: f32, y: f32, now: Duration) -> Option<Command> {
        let held = self.held.filter(|held| held.source == Source::Stick);
        let limit = if held.is_some() { STICK_OFF } else { STICK_ON };
        let (across, along) = match held.map(|held| held.direction) {
            Some(Direction::Left | Direction::Right) => (STICK_TURN, 1.0),
            Some(Direction::Up | Direction::Down) => (1.0, STICK_TURN),
            None => (1.0, 1.0),
        };
        let direction = if x.abs().max(y.abs()) < limit {
            None
        } else if x.abs() * across >= y.abs() * along {
            Some(if x.is_sign_positive() {
                Direction::Right
            } else {
                Direction::Left
            })
        } else {
            Some(if y.is_sign_positive() {
                Direction::Up
            } else {
                Direction::Down
            })
        };
        if direction == held.map(|held| held.direction) {
            return None;
        }
        if direction.is_none() {
            self.held = None;
        }
        direction.map(|direction| self.hold(direction, Source::Stick, now))
    }

    /// Time went by: repeats a direction that is held. At most one repeat is due, also after a long pause.
    pub fn advance(&mut self, now: Duration) -> Option<Command> {
        let held = self.held.as_mut()?;
        if now < held.next {
            return None;
        }
        held.next = now + REPEAT_INTERVAL;
        Some(Command::Move(held.direction))
    }

    fn hold(&mut self, direction: Direction, source: Source, now: Duration) -> Command {
        self.held = Some(Held {
            direction,
            source,
            next: now + REPEAT_DELAY,
        });
        Command::Move(direction)
    }
}

#[cfg(test)]
mod tests {
    use super::Direction::{Down, Left, Right, Up};
    use super::*;

    const NONE: Modifiers = Modifiers {
        control: false,
        shift: false,
        other: false,
    };
    const CONTROL: Modifiers = Modifiers {
        control: true,
        ..NONE
    };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..NONE
    };
    const OTHER: Modifiers = Modifiers {
        other: true,
        ..NONE
    };
    const KEYS: [Key; 14] = [
        Key::Arrow(Up),
        Key::Arrow(Down),
        Key::Arrow(Left),
        Key::Arrow(Right),
        Key::Enter,
        Key::Escape,
        Key::Backspace,
        Key::Menu,
        Key::F10,
        Key::Tab,
        Key::Backtab,
        Key::Character(','),
        Key::Character('/'),
        Key::Character(' '),
    ];

    /// The keys that give a command, with it.
    fn commands(modifiers: Modifiers, editing: bool) -> Vec<(Key, Command)> {
        let command = |key| Some((key, command(key, modifiers, editing)?));
        KEYS.into_iter().filter_map(command).collect()
    }

    #[test]
    fn plain_keys() {
        let expected = [
            (Key::Arrow(Up), Command::Move(Up)),
            (Key::Arrow(Down), Command::Move(Down)),
            (Key::Arrow(Left), Command::Move(Left)),
            (Key::Arrow(Right), Command::Move(Right)),
            (Key::Enter, Command::Activate),
            (Key::Escape, Command::Back),
            (Key::Backspace, Command::Back),
            (Key::Menu, Command::ItemMenu),
            (Key::Character('/'), Command::Search),
        ];
        assert_eq!(commands(NONE, false), expected);
    }

    #[test]
    fn a_text_field_keeps_the_keys_that_edit() {
        let expected = [
            (Key::Arrow(Up), Command::Move(Up)),
            (Key::Arrow(Down), Command::Move(Down)),
            (Key::Enter, Command::Activate),
            (Key::Escape, Command::Back),
            (Key::Menu, Command::ItemMenu),
        ];
        assert_eq!(commands(NONE, true), expected);
    }

    #[test]
    fn keys_with_control() {
        let expected = [
            (Key::Escape, Command::Back),
            (Key::Character(','), Command::Settings),
        ];
        assert_eq!(commands(CONTROL, false), expected);
        assert_eq!(commands(CONTROL, true), expected);
    }

    #[test]
    fn keys_with_shift() {
        let item_menu = (Key::F10, Command::ItemMenu);
        let back = (Key::Escape, Command::Back);
        let search = (Key::Character('/'), Command::Search);
        assert_eq!(commands(SHIFT, false), [back, item_menu, search]);
        assert_eq!(commands(SHIFT, true), [back, item_menu]);
    }

    #[test]
    fn with_other_modifiers_only_esc_counts() {
        let shifted = Modifiers {
            shift: true,
            ..OTHER
        };
        let controlled = Modifiers {
            control: true,
            ..OTHER
        };
        let both = Modifiers {
            control: true,
            ..SHIFT
        };
        for modifiers in [OTHER, shifted, controlled, both] {
            let expected = [(Key::Escape, Command::Back)];
            assert_eq!(commands(modifiers, false), expected, "{modifiers:?}");
        }
    }

    #[test]
    fn space_and_k_toggle_and_arrows_skip() {
        let players = |modifiers| {
            let keys = KEYS
                .into_iter()
                .chain([Key::Character('k'), Key::Character('K')]);
            let player = |key| Some((key, player_key(key, modifiers)?));
            keys.filter_map(player).collect::<Vec<_>>()
        };
        let toggle = |key| (Key::Character(key), PlayerKey::Toggle);
        let expected = [
            (Key::Arrow(Left), PlayerKey::Back10),
            (Key::Arrow(Right), PlayerKey::Forward10),
            toggle(' '),
            toggle('k'),
            toggle('K'),
        ];
        assert_eq!(players(NONE), expected);
        assert_eq!(players(SHIFT), [toggle(' '), toggle('k'), toggle('K')]);
    }

    #[test]
    fn keys_with_control_are_not_the_players() {
        for modifiers in [CONTROL, OTHER] {
            for key in KEYS.into_iter().chain([Key::Character('k')]) {
                assert_eq!(player_key(key, modifiers), None, "{key:?} {modifiers:?}");
            }
        }
    }

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    #[test]
    fn buttons_give_their_commands() {
        let mut gamepad = Gamepad::new();
        assert_eq!(gamepad.pressed(Button::A, ms(0)), Command::Activate);
        assert_eq!(gamepad.pressed(Button::B, ms(0)), Command::Back);
        assert_eq!(gamepad.advance(ms(5000)), None, "they do not repeat");
        for direction in [Up, Down, Left, Right] {
            let command = gamepad.pressed(Button::Pad(direction), ms(0));
            assert_eq!(command, Command::Move(direction));
        }
    }

    #[test]
    fn a_held_direction_repeats_after_a_delay_until_it_is_released() {
        let mut gamepad = Gamepad::new();
        gamepad.pressed(Button::Pad(Down), ms(1000));
        assert_eq!(gamepad.advance(ms(1399)), None);
        assert_eq!(gamepad.advance(ms(1400)), Some(Command::Move(Down)));
        assert_eq!(gamepad.advance(ms(1499)), None);
        assert_eq!(gamepad.advance(ms(1500)), Some(Command::Move(Down)));
        gamepad.released(Button::Pad(Up));
        gamepad.released(Button::A);
        assert_eq!(gamepad.advance(ms(1600)), Some(Command::Move(Down)));
        gamepad.released(Button::Pad(Down));
        assert_eq!(gamepad.advance(ms(5000)), None);
    }

    #[test]
    fn the_stick_counts_from_the_dead_zone_on() {
        let mut gamepad = Gamepad::new();
        assert_eq!(gamepad.stick(0.49, 0.0, ms(0)), None);
        assert_eq!(gamepad.advance(ms(5000)), None);
        assert_eq!(gamepad.stick(0.5, 0.0, ms(0)), Some(Command::Move(Right)));
        assert_eq!(gamepad.stick(0.9, 0.0, ms(10)), None, "it is held already");
        assert_eq!(gamepad.stick(0.36, 0.0, ms(20)), None);
        assert_eq!(gamepad.advance(ms(400)), Some(Command::Move(Right)));
        assert_eq!(gamepad.stick(0.34, 0.0, ms(410)), None);
        assert_eq!(gamepad.advance(ms(5000)), None);
        assert_eq!(gamepad.stick(0.4, 0.0, ms(5000)), None);
    }

    #[test]
    fn the_dominant_axis_of_the_stick_wins() {
        for (x, y, direction) in [
            (0.8, 0.7, Right),
            (-0.8, 0.7, Left),
            (0.7, 0.8, Up),
            (0.7, -0.8, Down),
            (0.7, 0.7, Right),
            (-0.7, -0.7, Left),
            (0.0, 0.6, Up),
            (0.0, -0.6, Down),
        ] {
            let command = Gamepad::new().stick(x, y, ms(0));
            assert_eq!(command, Some(Command::Move(direction)), "{x}, {y}");
        }
    }

    #[test]
    fn a_stick_that_turns_gives_the_new_direction() {
        let mut gamepad = Gamepad::new();
        gamepad.stick(0.9, 0.0, ms(0));
        assert_eq!(gamepad.stick(0.1, 0.9, ms(100)), Some(Command::Move(Up)));
        assert_eq!(gamepad.advance(ms(499)), None);
        assert_eq!(gamepad.advance(ms(500)), Some(Command::Move(Up)));
    }

    #[test]
    fn a_stick_near_the_diagonal_keeps_its_direction() {
        let mut gamepad = Gamepad::new();
        gamepad.stick(0.7, 0.6, ms(0));
        assert_eq!(gamepad.stick(0.6, 0.7, ms(10)), None);
        assert_eq!(gamepad.stick(0.6, 0.75, ms(20)), None, "at the limit");
        assert_eq!(gamepad.stick(0.6, 0.76, ms(30)), Some(Command::Move(Up)));
        assert_eq!(gamepad.stick(0.7, 0.6, ms(40)), None);
        assert_eq!(gamepad.stick(0.74, 0.6, ms(50)), None);
        assert_eq!(gamepad.stick(0.76, 0.6, ms(60)), Some(Command::Move(Right)));
        assert_eq!(
            gamepad.stick(-0.6, 0.7, ms(70)),
            Some(Command::Move(Left)),
            "the other way on the same axis"
        );
    }

    #[test]
    fn the_pad_and_the_stick_do_not_release_each_other() {
        let mut gamepad = Gamepad::new();
        gamepad.pressed(Button::Pad(Left), ms(0));
        assert_eq!(gamepad.stick(0.1, 0.0, ms(10)), None);
        assert_eq!(gamepad.advance(ms(400)), Some(Command::Move(Left)));
        assert_eq!(gamepad.stick(-0.9, 0.0, ms(410)), Some(Command::Move(Left)));
        gamepad.released(Button::Pad(Left));
        assert_eq!(gamepad.advance(ms(810)), Some(Command::Move(Left)));
    }

    #[test]
    fn a_press_soon_after_one_at_the_same_place_repeats_it() {
        let press = |x, y, time| Press {
            place: Point { x, y },
            at: ms(time),
        };
        let first = press(100.0, 50.0, 1000);
        assert!(press(100.0, 50.0, 1499).repeats(&first));
        assert!(!press(100.0, 50.0, 1500).repeats(&first), "too late");
        // 9.9 px and 10 px away.
        assert!(press(109.9, 50.0, 1200).repeats(&first));
        assert!(press(100.0, 40.1, 1200).repeats(&first));
        assert!(!press(106.0, 58.0, 1200).repeats(&first), "too far");
        assert!(!press(94.0, 42.0, 1200).repeats(&first), "too far");
    }
}
