//! The launcher and the shelf (docs/05 section 3.1, docs/12 section 8.8).

use sk_desk::keys::KeyEvent;
use sk_desk::launcher::{Act, Crash, Focus, Front, Launcher, State, TILES_MAX};
use sk_desk::layout::LAUNCHER_ROWS;
use stillkey_abi::keys::{
    BACKSPACE, CTRL, DELETE, DOWN, ENTER, ESC, LEFT, RIGHT, SHIFT, STATE_DOWN, STATE_REPEAT, STATE_UP, TAB, UP,
};
use stillkey_abi::launcher::{FAULTER, IMPOSTER, NOTES, REGISTRY, TICKER, WORKBENCH};

// Registry ids as a boot filesystem might give them: in no order.
const ID_NOTES: u32 = 4;
const ID_TICKER: u32 = 6;
const ID_FAULTER: u32 = 7;
const ID_WORKBENCH: u32 = 36;
const ID_IMPOSTER: u32 = 37;

const PID_WORKBENCH: u64 = 4;

/// The launcher as `init` names its programs, the unlisted one first.
fn named() -> Launcher {
    let mut launcher = Launcher::new();
    for (id, row) in [
        (ID_IMPOSTER, IMPOSTER),
        (ID_WORKBENCH, WORKBENCH),
        (ID_NOTES, NOTES),
        (ID_FAULTER, FAULTER),
        (ID_TICKER, TICKER),
    ] {
        assert!(launcher.entry(id, row));
    }
    launcher
}

/// The same with the Workbench's window there.
fn ready() -> Launcher {
    let mut launcher = named();
    assert!(launcher.client(PID_WORKBENCH, ID_WORKBENCH, false));
    launcher
}

fn down(key: u32) -> KeyEvent {
    KeyEvent { key, mods: 0, state: STATE_DOWN }
}

fn press(launcher: &mut Launcher, key: u32) -> Act {
    launcher.key(down(key))
}

fn names(launcher: &Launcher) -> Vec<&'static str> {
    (0..launcher.rows()).filter_map(|index| launcher.row(index)).map(|view| view.row.process).collect()
}

fn pids(launcher: &Launcher) -> Vec<u64> {
    launcher.tiles().iter().map(|tile| tile.pid).collect()
}

fn state(launcher: &Launcher, index: usize) -> State {
    launcher.row(index).unwrap().state
}

#[test]
fn the_rows_are_the_listed_programs_in_the_order_of_the_registry() {
    let launcher = named();
    assert_eq!(names(&launcher), ["notes", "ticker", "faulter", "workbench"]);
    assert_eq!(launcher.rows(), 4);
    assert!(launcher.row(4).is_none());
    let first = launcher.row(0).unwrap();
    assert_eq!((first.id, first.state, first.pid, first.files, first.crash), (ID_NOTES, State::Stopped, 0, 0, None));
    assert!((0..4).all(|index| state(&launcher, index) == State::Stopped));
    // The registry's listed rows all have a place in the list.
    assert!(REGISTRY.iter().filter(|row| row.listed).count() <= LAUNCHER_ROWS as usize);
    // An unlisted program is no row, and is known all the same.
    assert_eq!(launcher.registry(ID_IMPOSTER).map(|row| row.process), Some("imposter"));
    assert_eq!(launcher.registry(99), None);
}

#[test]
fn a_name_is_taken_once_and_only_for_a_row_of_the_registry() {
    let mut launcher = Launcher::new();
    assert!(!launcher.entry(1, REGISTRY.len() as u32));
    assert!(launcher.entry(ID_NOTES, NOTES));
    assert!(!launcher.entry(ID_NOTES, TICKER));
    assert!(!launcher.entry(ID_TICKER, NOTES));
    assert_eq!(names(&launcher), ["notes"]);
    // Without a name for the Workbench there is no Still key.
    assert!(!launcher.show_workbench());
    assert_eq!(launcher.front(), Front::Launcher);
}

#[test]
fn the_workbench_runs_once_its_window_is_there_and_stays_behind() {
    let mut launcher = named();
    assert_eq!(launcher.workbench(), None);
    assert!(launcher.client(PID_WORKBENCH, ID_WORKBENCH, false));
    assert_eq!(state(&launcher, 3), State::Running);
    assert_eq!(launcher.front(), Front::Launcher);
    assert_eq!(launcher.workbench(), Some(PID_WORKBENCH));
    assert_eq!(launcher.running(), 1);
    // The same PID has one tile.
    assert!(!launcher.client(PID_WORKBENCH, ID_NOTES, false));
    assert!(!launcher.client(0, ID_NOTES, false));
    assert_eq!(pids(&launcher), [PID_WORKBENCH]);
}

#[test]
fn enter_starts_a_stopped_app_once_and_its_window_comes_to_the_front() {
    let mut launcher = ready();
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_NOTES));
    assert_eq!(state(&launcher, 0), State::Starting);
    // On a starting one it does nothing, and a held key starts nothing.
    assert_eq!(press(&mut launcher, ENTER), Act::None);
    assert_eq!(launcher.key(KeyEvent { key: ENTER, mods: 0, state: STATE_REPEAT }), Act::None);
    assert_eq!(launcher.key(KeyEvent { key: ENTER, mods: 0, state: STATE_UP }), Act::None);
    assert_eq!(launcher.front(), Front::Launcher);

    assert!(launcher.client(5, ID_NOTES, false));
    assert_eq!(launcher.front(), Front::App(5));
    let row = launcher.row(0).unwrap();
    assert_eq!((row.state, row.pid), (State::Running, 5));
    assert_eq!(launcher.running(), 2);
}

#[test]
fn a_repeat_of_enter_starts_nothing() {
    let mut launcher = ready();
    assert_eq!(launcher.key(KeyEvent { key: ENTER, mods: 0, state: STATE_REPEAT }), Act::None);
    assert_eq!(state(&launcher, 0), State::Stopped);
}

#[test]
fn a_program_that_was_not_asked_for_gets_its_tile_only() {
    let mut launcher = ready();
    assert!(launcher.client(5, ID_IMPOSTER, false));
    assert_eq!(launcher.front(), Front::Launcher);
    assert_eq!(pids(&launcher), [PID_WORKBENCH, 5]);
    assert_eq!(launcher.rows(), 4);
    // A program `init` did not name has a tile as well.
    assert!(launcher.client(6, 99, false));
    assert_eq!(launcher.front(), Front::Launcher);
    assert_eq!(launcher.registry(99), None);
}

#[test]
fn an_asked_program_stays_behind_when_the_launcher_is_not_in_front_or_a_sheet_is_open() {
    let mut launcher = ready();
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_NOTES));
    assert!(launcher.show_workbench());
    assert!(launcher.client(5, ID_NOTES, false));
    assert_eq!(launcher.front(), Front::Workbench);

    launcher.show_launcher();
    press(&mut launcher, DOWN);
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_TICKER));
    assert!(launcher.client(6, ID_TICKER, true));
    assert_eq!(launcher.front(), Front::Launcher);
    assert_eq!(state(&launcher, 1), State::Running);
}

#[test]
fn enter_on_a_running_app_switches_and_does_not_start() {
    let mut launcher = ready();
    press(&mut launcher, ENTER);
    launcher.client(5, ID_NOTES, false);
    launcher.show_launcher();
    assert_eq!(press(&mut launcher, ENTER), Act::None);
    assert_eq!(launcher.front(), Front::App(5));
    // One that asks is switched to as well.
    launcher.show_launcher();
    launcher.set_asking(5, 1);
    assert_eq!(state(&launcher, 0), State::Asks);
    assert_eq!(launcher.asking(), 1);
    assert_eq!(press(&mut launcher, ENTER), Act::None);
    assert_eq!(launcher.front(), Front::App(5));
    assert_eq!(pids(&launcher), [PID_WORKBENCH, 5]);
}

#[test]
fn enter_on_a_crashed_app_starts_it_and_its_old_tile_goes() {
    let mut launcher = ready();
    press(&mut launcher, ENTER);
    launcher.client(5, ID_NOTES, false);
    launcher.set_files(5, 1);
    launcher.gone(5, true);
    // The launcher is in front again, and the tile stays, crashed.
    assert_eq!(launcher.front(), Front::Launcher);
    let row = launcher.row(0).unwrap();
    assert_eq!((row.state, row.pid, row.files), (State::Crashed, 0, 0));
    assert_eq!(pids(&launcher), [PID_WORKBENCH, 5]);
    assert!(launcher.tile_of(5).unwrap().crashed);
    assert_eq!(launcher.running(), 1);

    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_NOTES));
    assert_eq!(state(&launcher, 0), State::Starting);
    assert_eq!(pids(&launcher), [PID_WORKBENCH]);
    launcher.client(8, ID_NOTES, false);
    assert_eq!(launcher.front(), Front::App(8));
}

#[test]
fn a_start_that_failed_leaves_the_row_stopped() {
    let mut launcher = ready();
    press(&mut launcher, ENTER);
    launcher.start_failed(ID_NOTES);
    assert_eq!(state(&launcher, 0), State::Stopped);
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_NOTES));
}

#[test]
fn enter_on_the_workbench_is_the_still_key() {
    let mut launcher = ready();
    for _ in 0..3 {
        press(&mut launcher, DOWN);
    }
    assert_eq!(launcher.selected(), 3);
    assert_eq!(press(&mut launcher, ENTER), Act::Workbench);
    assert_eq!(state(&launcher, 3), State::Running);
    // And on its tile.
    press(&mut launcher, TAB);
    assert_eq!(launcher.focus(), Focus::Shelf);
    assert_eq!(press(&mut launcher, ENTER), Act::Workbench);
    assert_eq!(launcher.front(), Front::Launcher);
}

#[test]
fn the_tiles_are_the_workbench_first_then_the_order_of_arrival() {
    let mut launcher = named();
    launcher.client(5, ID_NOTES, false);
    launcher.client(6, ID_TICKER, false);
    launcher.client(PID_WORKBENCH, ID_WORKBENCH, false);
    launcher.client(7, ID_IMPOSTER, false);
    assert_eq!(pids(&launcher), [PID_WORKBENCH, 5, 6, 7]);
    // No room for a seventeenth.
    for pid in 10..10 + (TILES_MAX as u64 - 4) {
        assert!(launcher.client(pid, 99, false));
    }
    assert!(!launcher.client(90, 99, false));
    assert_eq!(launcher.tiles().len(), TILES_MAX);
}

#[test]
fn f9_goes_to_the_next_app_and_passes_the_workbench_and_the_crashed_by() {
    let mut launcher = ready();
    // No app: nothing happens.
    launcher.next_app();
    assert_eq!(launcher.front(), Front::Launcher);

    launcher.client(5, ID_NOTES, false);
    launcher.client(6, ID_TICKER, false);
    launcher.client(7, ID_FAULTER, false);
    launcher.gone(6, true);
    // From the launcher to the first.
    launcher.next_app();
    assert_eq!(launcher.front(), Front::App(5));
    // The crashed one is passed by, and after the last comes the first.
    launcher.next_app();
    assert_eq!(launcher.front(), Front::App(7));
    launcher.next_app();
    assert_eq!(launcher.front(), Front::App(5));
    // From the Workbench to the first.
    assert!(launcher.show_workbench());
    launcher.next_app();
    assert_eq!(launcher.front(), Front::App(5));
    // The only app stays.
    launcher.gone(7, false);
    launcher.next_app();
    assert_eq!(launcher.front(), Front::App(5));
}

#[test]
fn typing_filters_the_list_whatever_the_case() {
    let mut launcher = ready();
    press(&mut launcher, DOWN);
    press(&mut launcher, u32::from(b'O'));
    assert_eq!(names(&launcher), ["notes", "workbench"]);
    assert_eq!((launcher.filter(), launcher.selected()), ("O", 0));
    press(&mut launcher, u32::from(b'r'));
    assert_eq!(names(&launcher), ["workbench"]);
    assert_eq!(press(&mut launcher, ENTER), Act::Workbench);
    press(&mut launcher, u32::from(b'x'));
    assert_eq!(launcher.rows(), 0);
    assert!(launcher.row(0).is_none());
    // Nothing is selected, so nothing starts.
    assert_eq!(press(&mut launcher, ENTER), Act::None);
    press(&mut launcher, BACKSPACE);
    assert_eq!(launcher.filter(), "Or");
    press(&mut launcher, ESC);
    assert_eq!((launcher.filter(), launcher.rows(), launcher.selected()), ("", 4, 0));
    // A letter with Ctrl is no text.
    launcher.key(KeyEvent { key: u32::from(b't'), mods: CTRL, state: STATE_DOWN });
    assert_eq!(launcher.filter(), "");
    // A held letter is typed again, and the filter has an end.
    for _ in 0..40 {
        launcher.key(KeyEvent { key: u32::from(b't'), mods: SHIFT, state: STATE_REPEAT });
    }
    assert_eq!(launcher.filter().len(), 24);
}

#[test]
fn up_and_down_stay_inside_the_list() {
    let mut launcher = ready();
    press(&mut launcher, UP);
    assert_eq!(launcher.selected(), 0);
    for _ in 0..9 {
        launcher.key(KeyEvent { key: DOWN, mods: 0, state: STATE_REPEAT });
    }
    assert_eq!(launcher.selected(), 3);
    press(&mut launcher, UP);
    assert_eq!(launcher.selected(), 2);
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_FAULTER));
}

#[test]
fn right_opens_the_details_and_left_closes_them() {
    let mut launcher = ready();
    assert!(!launcher.details());
    press(&mut launcher, RIGHT);
    assert!(launcher.details());
    // Up, Down and Enter work with the details open.
    press(&mut launcher, DOWN);
    assert_eq!(launcher.selected(), 1);
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_TICKER));
    press(&mut launcher, LEFT);
    assert!(!launcher.details());
}

#[test]
fn tab_moves_between_the_list_and_the_shelf() {
    let mut launcher = named();
    // No tile: there is nothing to go to.
    press(&mut launcher, TAB);
    assert_eq!(launcher.focus(), Focus::List);

    launcher.client(PID_WORKBENCH, ID_WORKBENCH, false);
    launcher.client(5, ID_NOTES, false);
    launcher.client(6, ID_TICKER, false);
    press(&mut launcher, TAB);
    assert_eq!((launcher.focus(), launcher.shelf_selected()), (Focus::Shelf, 0));
    // Letters are no filter here.
    press(&mut launcher, u32::from(b't'));
    assert_eq!(launcher.filter(), "");
    press(&mut launcher, LEFT);
    assert_eq!(launcher.shelf_selected(), 0);
    for _ in 0..5 {
        press(&mut launcher, RIGHT);
    }
    assert_eq!(launcher.shelf_selected(), 2);
    // Delete dismisses only a tile that crashed.
    press(&mut launcher, DELETE);
    assert_eq!(pids(&launcher), [PID_WORKBENCH, 5, 6]);
    launcher.gone(6, true);
    assert_eq!(press(&mut launcher, ENTER), Act::None);
    assert_eq!(launcher.front(), Front::Launcher);
    press(&mut launcher, DELETE);
    assert_eq!(pids(&launcher), [PID_WORKBENCH, 5]);
    assert_eq!(launcher.shelf_selected(), 1);
    assert_eq!(press(&mut launcher, ENTER), Act::None);
    assert_eq!(launcher.front(), Front::App(5));

    launcher.show_launcher();
    launcher.key(KeyEvent { key: TAB, mods: SHIFT, state: STATE_DOWN });
    assert_eq!(launcher.focus(), Focus::List);
}

#[test]
fn the_selected_tile_stays_the_same_program_when_tiles_come_and_go() {
    let mut launcher = named();
    launcher.client(5, ID_NOTES, false);
    launcher.client(6, ID_TICKER, false);
    press(&mut launcher, TAB);
    press(&mut launcher, RIGHT);
    assert_eq!(launcher.tiles()[launcher.shelf_selected()].pid, 6);
    // The Workbench's tile goes in front of it.
    launcher.client(PID_WORKBENCH, ID_WORKBENCH, false);
    assert_eq!(launcher.tiles()[launcher.shelf_selected()].pid, 6);
    launcher.gone(5, false);
    assert_eq!(launcher.tiles()[launcher.shelf_selected()].pid, 6);
    launcher.gone(6, false);
    assert_eq!(launcher.tiles()[launcher.shelf_selected()].pid, PID_WORKBENCH);
    // With the last tile the focus goes back to the list.
    launcher.gone(PID_WORKBENCH, false);
    assert_eq!((launcher.focus(), launcher.tiles().len()), (Focus::List, 0));
}

#[test]
fn the_workbench_comes_to_the_front_and_leave_shows_what_was_there() {
    let mut launcher = ready();
    launcher.client(5, ID_NOTES, false);
    launcher.next_app();
    assert!(launcher.show_workbench());
    assert_eq!((launcher.front(), launcher.behind()), (Front::Workbench, Front::App(5)));
    // The Still key again changes nothing.
    assert!(launcher.show_workbench());
    assert_eq!(launcher.behind(), Front::App(5));
    launcher.leave();
    assert_eq!(launcher.front(), Front::App(5));
    // `Leave` from behind is nothing.
    launcher.leave();
    assert_eq!(launcher.front(), Front::App(5));

    // The app ends while the Workbench is in front.
    launcher.show_workbench();
    launcher.gone(5, true);
    assert_eq!(launcher.front(), Front::Workbench);
    launcher.leave();
    assert_eq!(launcher.front(), Front::Launcher);

    // From the launcher and back.
    launcher.show_workbench();
    launcher.leave();
    assert_eq!(launcher.front(), Front::Launcher);
    // F11 leaves the Workbench as well.
    launcher.show_workbench();
    launcher.show_launcher();
    assert_eq!(launcher.front(), Front::Launcher);
}

#[test]
fn a_workbench_that_is_gone_cannot_come_to_the_front() {
    let mut launcher = ready();
    launcher.show_workbench();
    launcher.gone(PID_WORKBENCH, true);
    assert_eq!(launcher.front(), Front::Launcher);
    assert_eq!(launcher.workbench(), None);
    assert!(!launcher.show_workbench());
    assert_eq!(state(&launcher, 3), State::Crashed);
}

#[test]
fn a_program_that_ends_leaves_the_front_to_the_launcher_and_loses_its_tile() {
    let mut launcher = ready();
    press(&mut launcher, ENTER);
    launcher.client(5, ID_NOTES, false);
    launcher.gone(5, false);
    assert_eq!(launcher.front(), Front::Launcher);
    assert_eq!(pids(&launcher), [PID_WORKBENCH]);
    assert_eq!(state(&launcher, 0), State::Stopped);
    // A PID without a tile changes nothing.
    let stamp = launcher.stamp();
    launcher.gone(77, true);
    assert_eq!(launcher.stamp(), stamp);
}

#[test]
fn a_row_says_what_its_program_reaches_and_how_it_last_crashed() {
    let mut launcher = ready();
    launcher.client(5, ID_NOTES, false);
    let stamp = launcher.stamp();
    launcher.set_files(5, 2);
    assert_eq!(launcher.row(0).unwrap().files, 2);
    assert_ne!(launcher.stamp(), stamp);
    // The same number again is no change.
    let stamp = launcher.stamp();
    launcher.set_files(5, 2);
    launcher.set_asking(5, 0);
    assert_eq!(launcher.stamp(), stamp);

    let crash = Crash { time_ms: 131_000, vector: 14, addr: 0 };
    launcher.set_crash(b"notes", crash);
    assert_eq!(launcher.row(0).unwrap().crash, Some(crash));
    assert_eq!(launcher.row(1).unwrap().crash, None);
    let stamp = launcher.stamp();
    launcher.set_crash(b"notes", crash);
    launcher.set_crash(b"nobody", crash);
    assert_eq!(launcher.stamp(), stamp);
}

#[test]
fn the_stamp_changes_with_what_is_shown() {
    let mut launcher = Launcher::new();
    let mut last = launcher.stamp();
    let mut changed = |launcher: &Launcher| {
        let changed = launcher.stamp() != last;
        last = launcher.stamp();
        changed
    };
    launcher.entry(ID_NOTES, NOTES);
    assert!(changed(&launcher));
    launcher.entry(ID_WORKBENCH, WORKBENCH);
    launcher.client(PID_WORKBENCH, ID_WORKBENCH, false);
    assert!(changed(&launcher));
    press(&mut launcher, DOWN);
    assert!(changed(&launcher));
    launcher.show_workbench();
    assert!(changed(&launcher));
    launcher.leave();
    assert!(changed(&launcher));
    launcher.client(5, ID_NOTES, false);
    assert!(changed(&launcher));
    launcher.next_app();
    assert!(changed(&launcher));
    launcher.show_launcher();
    assert!(changed(&launcher));
    launcher.gone(5, false);
    assert!(changed(&launcher));
}
