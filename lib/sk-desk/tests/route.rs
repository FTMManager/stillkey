//! Where a key goes, and the guard (docs/12 sections 8.6 and 9.3).

use sk_desk::keys::KeyEvent;
use sk_desk::route::{GUARD_MS, Place, Route, Router};
use stillkey_abi::keys::{
    ALT, CTRL, ENTER, F8, F9, F10, F11, F12, RIGHT, SHIFT, STATE_DOWN, STATE_REPEAT, STATE_UP, TAB,
};

const A: u32 = b'a' as u32;
const PLACES: [Place; 4] = [Place::Sheet, Place::Launcher, Place::Program(5), Place::Program(4)];

fn event(key: u32, mods: u32, state: u32) -> KeyEvent {
    KeyEvent { key, mods, state }
}

fn down(key: u32) -> KeyEvent {
    event(key, 0, STATE_DOWN)
}

fn repeat(key: u32) -> KeyEvent {
    event(key, 0, STATE_REPEAT)
}

fn up(key: u32) -> KeyEvent {
    event(key, 0, STATE_UP)
}

/// Whether the event reached a program, the launcher or a sheet.
fn reached(route: Route) -> bool {
    matches!(route, Route::Program(..) | Route::Launch(_) | Route::Sheet(_))
}

#[test]
fn a_reserved_key_reaches_nothing_in_any_place_with_any_modifier() {
    for place in PLACES {
        for mods in 0..8 {
            for key in [F8, F9, F10, F11, F12] {
                let mut router = Router::new();
                for state in [STATE_DOWN, STATE_REPEAT, STATE_REPEAT, STATE_UP] {
                    assert!(!reached(router.key(event(key, mods, state), place)), "{key:#x} {mods} {place:?}");
                }
                // And without its press, as after a start with the key held.
                for state in [STATE_REPEAT, STATE_UP] {
                    assert!(!reached(Router::new().key(event(key, mods, state), place)));
                }
            }
            if mods & ALT != 0 {
                let mut router = Router::new();
                for state in [STATE_DOWN, STATE_REPEAT, STATE_UP] {
                    assert!(!reached(router.key(event(TAB, mods, state), place)));
                }
            }
        }
    }
}

#[test]
fn a_reserved_key_acts_on_its_first_press_only() {
    let mut router = Router::new();
    let place = Place::Program(5);
    assert_eq!(router.key(down(F12), place), Route::Workbench);
    assert_eq!(router.key(repeat(F12), place), Route::None);
    assert_eq!(router.key(repeat(F12), place), Route::None);
    assert_eq!(router.key(up(F12), place), Route::None);
    assert_eq!(router.key(down(F12), place), Route::Workbench);
    assert_eq!(router.key(up(F12), place), Route::None);

    assert_eq!(router.key(down(F11), place), Route::Launcher);
    assert_eq!(router.key(down(F9), place), Route::NextApp);
    assert_eq!(router.key(event(TAB, ALT, STATE_DOWN), place), Route::NextApp);
    assert_eq!(router.key(event(F12, CTRL, STATE_DOWN), Place::Launcher), Route::Contrast);
    // A second press without a release is none.
    assert_eq!(router.key(event(F12, CTRL, STATE_DOWN), Place::Launcher), Route::None);
    router.key(up(F12), place);
    assert_eq!(router.key(event(F12, CTRL | SHIFT | ALT, STATE_DOWN), Place::Sheet), Route::Contrast);
    // F10 and F8 are `desktop`'s too (docs/13 section 8.6).
    assert_eq!(router.key(down(F10), place), Route::HandsOff);
    assert_eq!(router.key(down(F8), place), Route::Access);
}

#[test]
fn the_next_app_keys_do_nothing_while_a_sheet_is_open_and_the_others_act() {
    let mut router = Router::new();
    router.sheet_shown();
    assert_eq!(router.key(down(F9), Place::Sheet), Route::None);
    assert_eq!(router.key(event(TAB, ALT, STATE_DOWN), Place::Sheet), Route::None);
    assert_eq!(router.key(down(F12), Place::Sheet), Route::Workbench);
    assert_eq!(router.key(down(F11), Place::Sheet), Route::Launcher);
    // None of them is a press the sheet dropped.
    router.guard_from(0);
    assert_eq!(router.guard_over(GUARD_MS), Some(0));
}

#[test]
fn alt_tab_stays_reserved_when_alt_is_let_go_first() {
    let mut router = Router::new();
    let place = Place::Program(5);
    assert_eq!(router.key(event(TAB, ALT, STATE_DOWN), place), Route::NextApp);
    // The program that is in front now gets neither the repeat nor the
    // release of that Tab.
    assert_eq!(router.key(repeat(TAB), Place::Program(6)), Route::None);
    assert_eq!(router.key(up(TAB), Place::Program(6)), Route::None);
    // A Tab of its own it gets, and with it the release, whatever Alt does
    // meanwhile.
    assert_eq!(router.key(down(TAB), Place::Program(6)), Route::Program(6, down(TAB)));
    let held = event(TAB, ALT, STATE_REPEAT);
    assert_eq!(router.key(held, Place::Program(6)), Route::Program(6, held));
    let let_go = event(TAB, ALT, STATE_UP);
    assert_eq!(router.key(let_go, Place::Program(6)), Route::Program(6, let_go));
}

#[test]
fn a_press_goes_to_the_program_in_front_and_its_repeat_and_release_follow_it() {
    let mut router = Router::new();
    assert_eq!(router.key(down(A), Place::Program(5)), Route::Program(5, down(A)));
    assert_eq!(router.key(repeat(A), Place::Program(5)), Route::Program(5, repeat(A)));
    assert_eq!(router.key(up(A), Place::Program(5)), Route::Program(5, up(A)));
    // A release without a press, and one that comes twice.
    assert_eq!(router.key(up(A), Place::Program(5)), Route::None);
    assert_eq!(router.key(repeat(ENTER), Place::Program(5)), Route::None);
}

#[test]
fn the_release_of_a_key_reaches_only_the_program_that_got_its_press() {
    // Across a change of what is in front.
    let mut router = Router::new();
    assert_eq!(router.key(down(A), Place::Program(5)), Route::Program(5, down(A)));
    router.forget();
    assert_eq!(router.key(repeat(A), Place::Program(6)), Route::None);
    assert_eq!(router.key(up(A), Place::Program(6)), Route::None);
    assert_eq!(router.key(up(A), Place::Program(5)), Route::None);

    // Across a sheet.
    let mut router = Router::new();
    router.key(down(A), Place::Program(5));
    router.sheet_shown();
    router.guard_from(0);
    assert_eq!(router.key(repeat(A), Place::Sheet), Route::None);
    assert_eq!(router.key(up(A), Place::Sheet), Route::None);
    assert_eq!(router.guard_over(GUARD_MS), Some(0));
    router.sheet_closed();
    assert_eq!(router.key(up(A), Place::Program(5)), Route::None);

    // A press that the launcher got is not the next program's to release.
    let mut router = Router::new();
    assert_eq!(router.key(down(ENTER), Place::Launcher), Route::Launch(down(ENTER)));
    router.forget();
    assert_eq!(router.key(repeat(ENTER), Place::Program(5)), Route::None);
    assert_eq!(router.key(up(ENTER), Place::Program(5)), Route::None);
}

#[test]
fn the_launcher_gets_presses_and_repeats_and_no_release() {
    let mut router = Router::new();
    assert_eq!(router.key(down(RIGHT), Place::Launcher), Route::Launch(down(RIGHT)));
    assert_eq!(router.key(repeat(RIGHT), Place::Launcher), Route::Launch(repeat(RIGHT)));
    assert_eq!(router.key(up(RIGHT), Place::Launcher), Route::None);
    assert_eq!(router.key(repeat(RIGHT), Place::Launcher), Route::None);
    // A key that was pressed in a program is not the launcher's to repeat.
    router.key(down(A), Place::Program(5));
    router.forget();
    assert_eq!(router.key(repeat(A), Place::Launcher), Route::None);
}

#[test]
fn a_press_before_the_guard_ended_does_nothing_and_is_counted() {
    let mut router = Router::new();
    router.sheet_shown();
    assert!(router.guarded());
    assert_eq!(router.guard_end(), None);
    // Before the frame is out: the rest of the read that opened the sheet.
    assert_eq!(router.key(up(ENTER), Place::Sheet), Route::None);
    assert_eq!(router.key(down(RIGHT), Place::Sheet), Route::None);
    // The time does not run before the frame is out.
    assert_eq!(router.guard_over(10_000), None);
    router.guard_from(1_000);
    assert_eq!(router.guard_end(), Some(1_000 + GUARD_MS));
    // A second call does not move the end.
    router.guard_from(1_400);
    assert_eq!(router.guard_end(), Some(1_000 + GUARD_MS));
    assert_eq!(router.key(up(RIGHT), Place::Sheet), Route::None);
    assert_eq!(router.key(down(ENTER), Place::Sheet), Route::None);
    assert_eq!(router.guard_over(1_000 + GUARD_MS - 1), None);
    assert!(router.guarded());
    // The key that is read in the turn the guard ends is dropped too: the
    // keys of a turn come before the end.
    assert_eq!(router.key(down(A), Place::Sheet), Route::None);
    assert_eq!(router.guard_over(1_000 + GUARD_MS), Some(3));
    assert!(!router.guarded());
    assert_eq!(router.guard_end(), None);
    // The end is told once.
    assert_eq!(router.guard_over(9_000), None);
}

#[test]
fn after_the_guard_a_new_press_reaches_the_sheet_and_nothing_else_does() {
    let mut router = Router::new();
    router.sheet_shown();
    router.guard_from(0);
    // Enter is pressed under the guard and held past its end.
    assert_eq!(router.key(down(ENTER), Place::Sheet), Route::None);
    assert_eq!(router.guard_over(GUARD_MS), Some(1));
    assert_eq!(router.key(repeat(ENTER), Place::Sheet), Route::None);
    assert_eq!(router.key(up(ENTER), Place::Sheet), Route::None);
    // Let go and pressed again, it is an answer.
    assert_eq!(router.key(down(ENTER), Place::Sheet), Route::Sheet(down(ENTER)));
    assert_eq!(router.key(repeat(ENTER), Place::Sheet), Route::None);
    assert_eq!(router.key(up(ENTER), Place::Sheet), Route::None);
}

#[test]
fn every_sheet_has_a_guard_and_a_count_of_its_own() {
    let mut router = Router::new();
    router.sheet_shown();
    router.guard_from(0);
    router.key(down(A), Place::Sheet);
    assert_eq!(router.guard_over(GUARD_MS), Some(1));
    router.sheet_closed();
    assert!(!router.guarded());

    router.sheet_shown();
    assert!(router.guarded());
    assert_eq!(router.key(down(ENTER), Place::Sheet), Route::None);
    router.guard_from(2_000);
    assert_eq!(router.guard_over(2_000 + GUARD_MS), Some(1));
    // A sheet that left under its guard takes the count with it.
    router.sheet_shown();
    router.key(down(A), Place::Sheet);
    router.sheet_closed();
    assert_eq!(router.guard_over(99_000), None);
    router.sheet_shown();
    router.guard_from(0);
    assert_eq!(router.guard_over(GUARD_MS), Some(0));
}

#[test]
fn more_keys_than_can_be_noted_lose_their_release_and_nothing_else() {
    let mut router = Router::new();
    for key in 0..40u32 {
        let key = u32::from(b'0') + key;
        assert_eq!(router.key(down(key), Place::Program(5)), Route::Program(5, down(key)));
    }
    let first = u32::from(b'0');
    assert_eq!(router.key(up(first), Place::Program(5)), Route::Program(5, up(first)));
    let last = first + 39;
    assert_eq!(router.key(up(last), Place::Program(5)), Route::None);
}

// ---- F8 and F10 (docs/13 section 8.6) ---------------------------------------
//
// The API these tests ask for: `Route::HandsOff` for the first press of F10
// in every place, and `Route::Access` for the first press of F8 before a
// program. Neither key reaches a program, the launcher or a sheet.

#[test]
fn f10_is_hands_off_in_every_place_on_its_first_press() {
    for place in PLACES {
        for mods in 0..8 {
            let mut router = Router::new();
            assert_eq!(router.key(event(F10, mods, STATE_DOWN), place), Route::HandsOff, "{mods} {place:?}");
            assert_eq!(router.key(event(F10, mods, STATE_REPEAT), place), Route::None);
            assert_eq!(router.key(event(F10, mods, STATE_UP), place), Route::None);
            assert_eq!(router.key(event(F10, mods, STATE_DOWN), place), Route::HandsOff, "and on the next");
        }
    }
}

#[test]
fn f10_acts_under_the_guard_of_a_sheet_and_is_no_press_the_sheet_dropped() {
    let mut router = Router::new();
    router.sheet_shown();
    // Before the sheet's frame is out, and after.
    assert_eq!(router.key(down(F10), Place::Sheet), Route::HandsOff);
    router.key(up(F10), Place::Sheet);
    router.guard_from(0);
    assert_eq!(router.key(down(F10), Place::Sheet), Route::HandsOff);
    assert_eq!(router.guard_over(GUARD_MS), Some(0));
}

#[test]
fn f8_asks_for_the_access_sheet_before_a_program_and_does_nothing_elsewhere() {
    for mods in 0..8 {
        let mut router = Router::new();
        assert_eq!(router.key(event(F8, mods, STATE_DOWN), Place::Program(5)), Route::Access, "{mods}");
        assert_eq!(router.key(event(F8, mods, STATE_REPEAT), Place::Program(5)), Route::None);
        assert_eq!(router.key(event(F8, mods, STATE_UP), Place::Program(5)), Route::None);
        for place in [Place::Sheet, Place::Launcher] {
            let mut router = Router::new();
            for state in [STATE_DOWN, STATE_REPEAT, STATE_UP] {
                assert_eq!(router.key(event(F8, mods, state), place), Route::None, "{mods} {place:?}");
            }
        }
    }
    // Under a guard it is no press the sheet dropped.
    let mut router = Router::new();
    router.sheet_shown();
    router.guard_from(0);
    router.key(down(F8), Place::Sheet);
    assert_eq!(router.guard_over(GUARD_MS), Some(0));
}

#[test]
fn the_two_new_keys_leave_the_keys_that_are_down_where_they_were() {
    let mut router = Router::new();
    assert_eq!(router.key(down(A), Place::Program(5)), Route::Program(5, down(A)));
    assert_eq!(router.key(down(F10), Place::Program(5)), Route::HandsOff);
    assert_eq!(router.key(down(F8), Place::Program(5)), Route::Access);
    assert_eq!(router.key(repeat(A), Place::Program(5)), Route::Program(5, repeat(A)));
    assert_eq!(router.key(up(A), Place::Program(5)), Route::Program(5, up(A)));
}
