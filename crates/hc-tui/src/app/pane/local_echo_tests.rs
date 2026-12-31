//! Intent: pin when local echo may show and when it must not.
//! Constraints: plain arithmetic on `Instant`s and a one-row text screen.
//! Boundary conditions: covered case by case in the test names.

use super::*;

const SLOW: Duration = Duration::from_millis(200);
const FAST: Duration = Duration::from_millis(10);
const COLS: u16 = 20;

/// Intent: a one-row program screen. Constraints: ASCII, row 0 only.
/// Boundary conditions: past the text every cell is blank.
struct Rig {
    echo: LocalEcho,
    line: String,
    cursor: u16,
    now: Instant,
}

/// Intent: read one cell of `line`. Constraints: ASCII text.
/// Boundary conditions: `None` off row 0 or past the width.
fn at(line: &str, col: u16, row: u16) -> Option<char> {
    (row == 0 && col < COLS).then(|| line.chars().nth(col.into()).unwrap_or(' '))
}

/// Intent: the steps a user and a program take. Constraints: only moves
/// `now` forward. Boundary conditions: none, each step is total.
impl Rig {
    fn new(line: &str) -> Self {
        Rig {
            echo: LocalEcho::default(),
            line: line.into(),
            cursor: line.len() as u16,
            now: Instant::now(),
        }
    }

    fn key(&mut self, ch: char) {
        let (line, cursor) = (&self.line, (self.cursor, 0));
        self.echo
            .typed(ch, cursor, COLS, |c, r| at(line, c, r), self.now);
    }

    fn backspace(&mut self) {
        let (line, cursor) = (&self.line, (self.cursor, 0));
        self.echo.erased(cursor, |c, r| at(line, c, r), self.now);
    }

    fn screen(&mut self, line: &str, cursor: u16) {
        (self.line, self.cursor) = (line.into(), cursor);
        self.echo
            .settle(Some((cursor, 0)), |c, r| at(line, c, r), self.now);
    }

    fn echoed(&mut self, line: &str) {
        self.screen(line, line.len() as u16);
    }

    fn shown(&self) -> String {
        self.echo.visible().map(|guess| guess.ch).collect()
    }

    /// Types and echoes one key after `delay`, then lets input settle.
    fn warmed(line: &str, delay: Duration) -> Self {
        let mut rig = Rig::new(line);
        rig.key('a');
        rig.now += delay;
        rig.echoed(&format!("{line}a"));
        rig.now += SETTLE_MAX;
        rig
    }
}

#[test]
fn a_slow_link_shows_typed_characters_until_they_are_echoed() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.key('b');
    rig.key('c');
    assert_eq!(rig.shown(), "bc");
    let cols: Vec<_> = rig.echo.visible().map(|guess| guess.col).collect();
    assert_eq!(cols, [3, 4]);
    rig.now += SLOW;
    rig.echoed("$ ab");
    assert_eq!(rig.shown(), "c");
    rig.echoed("$ abc");
    assert_eq!(rig.shown(), "");
}

#[test]
fn a_fast_link_shows_nothing_and_never_wakes_the_client() {
    let mut rig = Rig::warmed("$ ", FAST);
    rig.key('b');
    assert_eq!(rig.shown(), "");
    assert_eq!(rig.echo.wake(), None);
}

#[test]
fn a_password_typed_after_enter_is_never_shown() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.echo.interrupted(rig.now);
    rig.now += SLOW;
    rig.echoed("Password: ");
    rig.now += SETTLE_MAX;
    for ch in "secret".chars() {
        rig.key(ch);
        assert_eq!(rig.shown(), "");
        rig.now += SLOW;
        rig.echoed("Password: ");
        assert_eq!(rig.shown(), "");
    }
}

#[test]
fn a_masked_password_drops_the_guesses() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.echo.interrupted(rig.now);
    rig.now += SETTLE_MAX;
    rig.key('s');
    rig.key('e');
    rig.now += SLOW;
    rig.echoed("$ a*");
    assert_eq!(rig.shown(), "");
    assert!(rig.echo.guesses.is_empty());
}

#[test]
fn a_program_that_stops_echoing_hides_the_guesses_again() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.key('b');
    assert_eq!(rig.shown(), "b");
    let due = rig.echo.wake().unwrap();
    assert!(rig.echo.fire(due), "the new guess asks for a frame");
    rig.now = rig.echo.wake().unwrap();
    assert_eq!(rig.now, due + EXPIRE_MIN);
    assert!(rig.echo.fire(rig.now), "the expiry asks for a frame");
    assert_eq!(rig.shown(), "");
    rig.now += SETTLE_MAX;
    rig.key('c');
    assert_eq!(rig.shown(), "", "trust needs a new echo");
}

#[test]
fn typing_over_an_erased_character_waits_for_the_erasure() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.backspace();
    rig.key('x');
    assert_eq!(rig.shown(), "x");
    assert_eq!(rig.echo.visible().next().unwrap().col, 2);
    rig.echoed("$ a");
    assert_eq!(rig.shown(), "x", "the old character is not a wrong guess");
    rig.echoed("$ ");
    assert_eq!(rig.shown(), "x");
    rig.now += SLOW;
    rig.echoed("$ x");
    assert_eq!(rig.shown(), "");
    assert!(rig.echo.confirmed);
}

#[test]
fn erasing_a_guess_removes_it_and_its_late_echo_is_harmless() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.key('b');
    rig.key('c');
    rig.backspace();
    rig.key('d');
    assert_eq!(rig.shown(), "bd");
    rig.now += SLOW;
    rig.echoed("$ abc");
    assert_eq!(rig.shown(), "d");
    rig.echoed("$ ab");
    rig.echoed("$ abd");
    assert_eq!(rig.shown(), "");
    assert!(rig.echo.confirmed);
}

#[test]
fn retyping_the_erased_character_measures_nothing() {
    let mut rig = Rig::warmed("$ ", SLOW);
    let before = rig.echo.echo;
    rig.backspace();
    rig.key('a');
    rig.echoed("$ a");
    assert_eq!(rig.echo.echo, before);
}

#[test]
fn a_cursor_on_another_row_or_out_of_view_drops_the_guesses() {
    for cursor in [Some((0, 1)), Some((1, 0)), None] {
        let mut rig = Rig::warmed("$ ", SLOW);
        rig.key('b');
        let line = rig.line.clone();
        rig.echo.settle(cursor, |c, r| at(&line, c, r), rig.now);
        assert_eq!(rig.shown(), "", "{cursor:?}");
    }
}

#[test]
fn text_under_the_cursor_wide_characters_and_the_last_column_are_not_guessed() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.key('中');
    assert_eq!(rig.shown(), "");
    rig.now += SETTLE_MAX;
    rig.screen("$ ab", 3);
    rig.key('x');
    assert_eq!(rig.shown(), "");
    rig.now += SETTLE_MAX;
    rig.screen("$ a", COLS - 1);
    rig.key('x');
    assert_eq!(rig.shown(), "");
}

#[test]
fn nothing_is_guessed_while_unguessed_input_is_in_flight() {
    let mut rig = Rig::warmed("$ ", SLOW);
    rig.key('中');
    rig.key('b');
    assert!(rig.echo.guesses.is_empty());
    rig.now += SETTLE_MAX;
    rig.key('b');
    assert_eq!(rig.shown(), "b");
}

#[test]
fn one_slow_echo_on_a_fast_link_does_not_switch_it_on() {
    let mut echo = LocalEcho::default();
    echo.measured(FAST);
    echo.measured(Duration::from_millis(500));
    assert!(!echo.slow);
    for _ in 0..8 {
        echo.measured(SLOW);
    }
    assert!(echo.slow);
    for _ in 0..16 {
        echo.measured(FAST);
    }
    assert!(!echo.slow);
}
