//! `desktop`'s decisions as one piece: the keyboard's bytes and `permd`'s
//! messages in, what to do and what to report out (docs/12 sections 8.6, 8.7
//! and 9.3).

use sk_desk::copies::Copies;
use sk_desk::desk::{Bar, Desk, Effect, STRIP_MS};
use sk_desk::keys::KeyEvent;
use sk_desk::launcher::{Crash, Front};
use sk_desk::prompt::{Focus, Kind};
use sk_desk::route::GUARD_MS;
use sk_ui::Rect;
use stillkey_abi::action::READ;
use stillkey_abi::keys::{
    ALT, CTRL, DOWN, ENTER, ESC, F9, F11, F12, RIGHT, SPACE, STATE_DOWN, STATE_REPEAT, STATE_UP, TAB,
};
use stillkey_abi::launcher::{FAULTER, IMPOSTER, NOTES, TICKER, WORKBENCH};
use stillkey_abi::msg::{OUTCOME_GRANTED, OUTCOME_NO_FILE};

// Registry ids as a boot filesystem might give them.
const ID_NOTES: u32 = 4;
const ID_TICKER: u32 = 6;
const ID_FAULTER: u32 = 7;
const ID_WORKBENCH: u32 = 36;
const ID_IMPOSTER: u32 = 37;

const BENCH: u64 = 4;
const A: u32 = b'a' as u32;

const ROWS: [&str; 4] = [
    "SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=stopped",
    "SK:DESKTOP:ROW i=1 id=6 name=ticker access=none state=stopped",
    "SK:DESKTOP:ROW i=2 id=7 name=faulter access=none state=stopped",
    "SK:DESKTOP:ROW i=3 id=36 name=workbench access=system state=running",
];

fn event(key: u32, mods: u32, state: u32) -> KeyEvent {
    KeyEvent { key, mods, state }
}

fn down(key: u32) -> KeyEvent {
    event(key, 0, STATE_DOWN)
}

fn up(key: u32) -> KeyEvent {
    event(key, 0, STATE_UP)
}

/// A press and its release; what the press did.
fn tap(desk: &mut Desk, key: u32) -> Option<Effect> {
    let effect = desk.key(down(key));
    desk.key(up(key));
    effect
}

/// The desk when `init` has named its programs and the Workbench has its
/// window: what the first frame shows.
fn started() -> Desk {
    let mut desk = Desk::new(false);
    for (id, row) in [
        (ID_NOTES, NOTES),
        (ID_TICKER, TICKER),
        (ID_FAULTER, FAULTER),
        (ID_WORKBENCH, WORKBENCH),
        (ID_IMPOSTER, IMPOSTER),
    ] {
        assert!(desk.entry(id, row));
    }
    assert!(desk.client(BENCH, ID_WORKBENCH));
    desk
}

/// The same with Notes started from the launcher, as PID 5.
fn with_notes() -> Desk {
    let mut desk = started();
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
    assert!(desk.client(5, ID_NOTES));
    desk
}

/// The same with Ticker started too, as PID 6, and in front.
fn with_two() -> Desk {
    let mut desk = with_notes();
    tap(&mut desk, F11);
    tap(&mut desk, DOWN);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_TICKER)));
    assert!(desk.client(6, ID_TICKER));
    assert_eq!(desk.front(), Front::App(6));
    desk
}

/// Every line that waits, as the budget lets them out.
fn lines(copies: &mut Copies) -> Vec<String> {
    let mut out = Vec::new();
    let mut now = 0;
    while !copies.is_empty() {
        while let Some(text) = copies.next(now) {
            out.push(text.as_str().to_string());
        }
        now += 1000;
    }
    out
}

/// What a report of the frame adds to the log.
fn report(desk: &mut Desk, bar: &Bar, shown: Option<(u64, u32)>) -> Vec<String> {
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(bar, shown, &mut copies);
    lines(&mut copies)
}

#[test]
fn the_first_frame_is_reported_row_by_row_then_the_launcher_the_front_and_the_bar() {
    let mut desk = started();
    let mut expected: Vec<&str> = ROWS.to_vec();
    expected.extend([
        "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0",
        "SK:DESKTOP:FRONT view=launcher pid=0 name=-",
        "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-",
    ]);
    assert_eq!(report(&mut desk, &Bar::default(), None), expected);
}

#[test]
fn a_frame_that_shows_the_same_is_not_reported_again() {
    let mut desk = started();
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(&Bar::default(), None, &mut copies);
    assert_eq!(lines(&mut copies).len(), 7);
    // The time of the bar is no line.
    desk.report(&Bar { up_s: 9, ..Bar::default() }, None, &mut copies);
    assert!(copies.is_empty());
    // What the bar counts is.
    desk.report(&Bar { grants: 1, crashes: 2, debug: true, up_s: 9 }, None, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:BAR band=normal running=1 grants=1 crashes=2 asking=0 debug=1 app=-"]);
}

#[test]
fn the_launcher_s_keys_are_reported_as_they_change_it() {
    let mut desk = started();
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(&Bar::default(), None, &mut copies);
    lines(&mut copies);
    assert_eq!(tap(&mut desk, DOWN), None);
    desk.report(&Bar::default(), None, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:LAUNCHER rows=4 sel=1 focus=list details=0 filter=0"]);
    // A filter leaves other rows, and each row that changed is a line.
    assert_eq!(tap(&mut desk, u32::from(b'k')), None);
    desk.report(&Bar::default(), None, &mut copies);
    assert_eq!(
        lines(&mut copies),
        [
            "SK:DESKTOP:ROW i=0 id=6 name=ticker access=none state=stopped",
            "SK:DESKTOP:ROW i=1 id=36 name=workbench access=system state=running",
            "SK:DESKTOP:LAUNCHER rows=2 sel=0 focus=list details=0 filter=1",
        ]
    );
}

#[test]
fn enter_asks_for_the_selected_program_and_its_window_comes_to_the_front() {
    let mut desk = started();
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(&Bar::default(), None, &mut copies);
    lines(&mut copies);

    assert_eq!(desk.key(down(ENTER)), Some(Effect::Start(ID_NOTES)));
    assert_eq!(desk.key(up(ENTER)), None);
    assert_eq!(desk.front(), Front::Launcher);
    desk.report(&Bar::default(), None, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=starting"]);
    // A second Enter does not ask again.
    assert_eq!(tap(&mut desk, ENTER), None);

    assert!(desk.client(5, ID_NOTES));
    assert_eq!(desk.front(), Front::App(5));
    assert_eq!(desk.name_of(5), "notes");
    desk.report(&Bar::default(), Some((5, 1)), &mut copies);
    // No row and no launcher line while an app is in front; the frame's
    // number comes last.
    assert_eq!(
        lines(&mut copies),
        [
            "SK:DESKTOP:FRONT view=app pid=5 name=notes",
            "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=0 debug=0 app=-",
            "SK:DESKTOP:SHOWN pid=5 seq=1",
        ]
    );
    desk.report(&Bar::default(), Some((5, 2)), &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:SHOWN pid=5 seq=2"]);
}

#[test]
fn a_window_is_taken_once_for_a_pid() {
    let mut desk = with_notes();
    assert!(!desk.client(5, ID_TICKER));
    assert!(!desk.client(0, ID_TICKER));
    assert_eq!(desk.launcher().tiles().len(), 2);
    assert_eq!(desk.name_of(77), "unknown");
}

#[test]
fn a_key_goes_to_the_program_in_front_with_its_release() {
    let mut desk = with_notes();
    assert_eq!(desk.key(down(A)), Some(Effect::Key(5, down(A))));
    assert_eq!(desk.key(up(A)), Some(Effect::Key(5, up(A))));
    // The launcher's keys do nothing to the launcher now.
    assert_eq!(desk.key(down(DOWN)), Some(Effect::Key(5, down(DOWN))));
    assert_eq!(desk.launcher().selected(), 0);
}

#[test]
fn f12_puts_the_workbench_in_front_and_its_leave_gives_the_front_back() {
    let mut desk = with_notes();
    assert_eq!(tap(&mut desk, F12), None);
    assert_eq!(desk.front(), Front::Workbench);
    // The Workbench has the whole screen: no row, no launcher line, no bar.
    assert_eq!(
        report(&mut desk, &Bar::default(), Some((BENCH, 3))),
        ["SK:DESKTOP:FRONT view=workbench pid=4 name=workbench", "SK:DESKTOP:SHOWN pid=4 seq=3"]
    );
    assert_eq!(desk.key(down(A)), Some(Effect::Key(BENCH, down(A))));
    assert_eq!(desk.key(up(A)), Some(Effect::Key(BENCH, up(A))));
    // Only the Workbench can leave.
    desk.leave(5);
    assert_eq!(desk.front(), Front::Workbench);
    desk.leave(BENCH);
    assert_eq!(desk.front(), Front::App(5));
    // And only from the front.
    desk.leave(BENCH);
    assert_eq!(desk.front(), Front::App(5));
    tap(&mut desk, F11);
    assert_eq!(desk.front(), Front::Launcher);
    desk.leave(BENCH);
    assert_eq!(desk.front(), Front::Launcher);
}

#[test]
fn without_a_workbench_f12_does_nothing() {
    let mut desk = Desk::new(false);
    assert!(desk.entry(ID_NOTES, NOTES) && desk.entry(ID_WORKBENCH, WORKBENCH));
    assert_eq!(tap(&mut desk, F12), None);
    assert_eq!(desk.front(), Front::Launcher);
    // The launcher works all the same.
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
    let lines = report(&mut desk, &Bar::default(), None);
    assert!(lines.contains(&"SK:DESKTOP:ROW i=1 id=36 name=workbench access=system state=stopped".to_string()));
    assert!(
        lines.contains(&"SK:DESKTOP:BAR band=normal running=0 grants=0 crashes=0 asking=0 debug=0 app=-".to_string())
    );
}

#[test]
fn ctrl_f12_switches_the_theme_wherever_it_is_pressed() {
    let mut desk = with_notes();
    assert!(!desk.contrast());
    assert_eq!(desk.key(event(F12, CTRL, STATE_DOWN)), Some(Effect::Theme));
    assert_eq!(desk.key(event(F12, CTRL, STATE_UP)), None);
    assert!(desk.contrast());
    assert_eq!(desk.front(), Front::App(5), "it is not the Workbench's key");
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(&Bar::default(), None, &mut copies);
    assert_eq!(lines(&mut copies).last().map(String::as_str), Some("SK:DESKTOP:THEME theme=contrast"));
    assert_eq!(desk.key(event(F12, CTRL, STATE_DOWN)), Some(Effect::Theme));
    desk.report(&Bar::default(), None, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:THEME theme=normal"]);

    // A desk that starts in Contrast+ reports no switch.
    let mut desk = Desk::new(true);
    assert!(desk.contrast());
    assert!(!report(&mut desk, &Bar::default(), None).iter().any(|line| line.contains("THEME")));
}

#[test]
fn the_release_of_a_key_does_not_follow_to_the_next_app() {
    let mut desk = with_two();
    assert_eq!(desk.key(down(A)), Some(Effect::Key(6, down(A))));
    assert_eq!(desk.key(down(F9)), None);
    assert_eq!(desk.front(), Front::App(5));
    // Notes did not get the press, so it gets no release; Ticker is not in
    // front, so it gets none either.
    assert_eq!(desk.key(up(A)), None);
    assert_eq!(desk.key(up(F9)), None);
    assert_eq!(desk.key(down(A)), Some(Effect::Key(5, down(A))));
}

#[test]
fn f9_and_alt_tab_go_round_the_apps_and_pass_the_workbench_by() {
    let mut desk = with_two();
    tap(&mut desk, F9);
    assert_eq!(desk.front(), Front::App(5));
    assert_eq!(desk.key(event(TAB, ALT, STATE_DOWN)), None);
    assert_eq!(desk.front(), Front::App(6));
    // Alt is let go before Tab: the app in front gets nothing of that Tab.
    assert_eq!(desk.key(up(TAB)), None);
    tap(&mut desk, F12);
    tap(&mut desk, F9);
    assert_eq!(desk.front(), Front::App(5), "from the Workbench the first app");
    assert_eq!(report(&mut desk, &Bar::default(), None)[0], "SK:DESKTOP:FRONT view=app pid=5 name=notes");
}

#[test]
fn the_keyboard_s_bytes_are_keys() {
    let mut desk = started();
    // Down, pressed and let go: E0 50, E0 D0.
    for byte in [0xE0, 0x50, 0xE0, 0xD0] {
        assert_eq!(desk.byte(byte), None);
    }
    assert_eq!(desk.launcher().selected(), 1);
    // Enter: 1C, 9C.
    assert_eq!(desk.byte(0x1C), Some(Effect::Start(ID_TICKER)));
    assert_eq!(desk.byte(0x9C), None);
    assert!(desk.client(6, ID_TICKER));
    // `a`, held: the second make code is a repeat.
    assert_eq!(desk.byte(0x1E), Some(Effect::Key(6, down(A))));
    assert_eq!(desk.byte(0x1E), Some(Effect::Key(6, event(A, 0, 2))));
    assert_eq!(desk.byte(0x9E), Some(Effect::Key(6, up(A))));
    // F11: 57, D7.
    assert_eq!((desk.byte(0x57), desk.byte(0xD7)), (None, None));
    assert_eq!(desk.front(), Front::Launcher);
}

#[test]
fn a_program_that_ended_gives_the_front_to_the_launcher() {
    let mut desk = with_notes();
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(&Bar::default(), None, &mut copies);
    lines(&mut copies);
    assert_eq!(desk.key(down(A)), Some(Effect::Key(5, down(A))));
    desk.gone(5, false);
    assert_eq!(desk.front(), Front::Launcher);
    // The key that is still down is not the launcher's.
    assert_eq!(desk.key(event(A, 0, 2)), None);
    assert_eq!(desk.launcher().filter(), "");
    desk.report(&Bar::default(), None, &mut copies);
    let mut expected: Vec<&str> = ROWS.to_vec();
    expected.extend([
        "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0",
        "SK:DESKTOP:FRONT view=launcher pid=0 name=-",
        "SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=0 debug=0 app=-",
    ]);
    assert_eq!(lines(&mut copies), expected);
}

#[test]
fn a_program_that_crashed_keeps_its_row_s_word_and_is_not_counted_as_running() {
    let mut desk = started();
    tap(&mut desk, DOWN);
    tap(&mut desk, DOWN);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_FAULTER)));
    assert!(desk.client(7, ID_FAULTER));
    desk.gone(7, true);
    desk.set_crash(b"faulter", Crash { time_ms: 61_000, vector: 14, addr: 0x10 });
    assert_eq!(desk.front(), Front::Launcher);
    let lines = report(&mut desk, &Bar { crashes: 1, ..Bar::default() }, None);
    assert!(lines.contains(&"SK:DESKTOP:ROW i=2 id=7 name=faulter access=none state=crashed".to_string()));
    assert!(
        lines.contains(&"SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=1 asking=0 debug=0 app=-".to_string())
    );
    assert_eq!(desk.launcher().row(2).unwrap().crash.map(|crash| crash.vector), Some(14));
}

#[test]
fn a_start_that_failed_is_a_stopped_row_again() {
    let mut desk = started();
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
    desk.start_failed(ID_NOTES);
    let lines = report(&mut desk, &Bar::default(), None);
    assert_eq!(lines[0], ROWS[0]);
    // And Enter asks again.
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
}

#[test]
fn a_program_that_was_not_asked_for_gets_a_tile_and_not_the_front() {
    let mut desk = started();
    assert!(desk.client(9, ID_IMPOSTER));
    assert_eq!(desk.front(), Front::Launcher);
    let lines = report(&mut desk, &Bar::default(), None);
    assert_eq!(
        lines.last().map(String::as_str),
        Some("SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=0 debug=0 app=-")
    );
    // F9 shows it.
    tap(&mut desk, F9);
    assert_eq!(report(&mut desk, &Bar::default(), None)[0], "SK:DESKTOP:FRONT view=app pid=9 name=imposter");
}

#[test]
fn the_files_a_program_reaches_are_its_row_s_access() {
    let mut desk = with_notes();
    desk.set_files(5, 1);
    tap(&mut desk, F11);
    let lines = report(&mut desk, &Bar { grants: 1, ..Bar::default() }, None);
    assert_eq!(lines[0], "SK:DESKTOP:ROW i=0 id=4 name=notes access=files:1 state=running");
    assert!(
        lines.contains(&"SK:DESKTOP:BAR band=normal running=2 grants=1 crashes=0 asking=0 debug=0 app=-".to_string())
    );
}

// ---- Requests, the sheet, the guard and the strip (docs/12 section 9.3) ----

const WELCOME: &[u8] = b"/docs/welcome.txt";
const SECOND: &[u8] = b"/docs/second.txt";
const SHEET: Rect = Rect::new(320, 190, 640, 452);
const SHEET_DENY: &str = "SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=deny";
const BAR_TRUSTED: &str = "SK:DESKTOP:BAR band=trusted running=2 grants=0 crashes=0 asking=1 debug=0 app=notes";
const BAR_QUIET: &str = "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=0 debug=0 app=-";
const PROMPT: &str = "SK:DESKTOP:PROMPT app=notes path=/docs/welcome.txt action=read";
const STRIP_GONE: &str = "SK:DESKTOP:STRIP kind=none app=- path=-";

/// The `STRIP` lines among these.
fn strip_lines(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().filter(|line| line.starts_with("SK:DESKTOP:STRIP ")).collect()
}

fn deny(request_id: u64) -> Option<Effect> {
    Some(Effect::Answer { request_id, allow: false })
}

fn allow(request_id: u64) -> Option<Effect> {
    Some(Effect::Answer { request_id, allow: true })
}

/// Notes in front with its request 1, which opens the sheet.
fn asking() -> Desk {
    let mut desk = with_notes();
    desk.set_sheet(SHEET);
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, WELCOME), None);
    desk
}

/// The same when the sheet's frame is out and its guard has ended, at the
/// time [`GUARD_MS`]. The lines so far are taken.
fn answerable() -> (Desk, Copies) {
    let mut desk = asking();
    let mut copies = Copies::new("SK:DESKTOP");
    desk.report(&Bar::default(), None, &mut copies);
    desk.guard_from(0, &mut copies);
    desk.tick(GUARD_MS, &mut copies);
    lines(&mut copies);
    (desk, copies)
}

/// What the next frame adds to the log.
fn frame(desk: &mut Desk, copies: &mut Copies) -> Vec<String> {
    desk.report(&Bar::default(), None, copies);
    lines(copies)
}

#[test]
fn a_request_of_the_app_in_front_opens_its_sheet_and_the_frame_reports_it() {
    let mut desk = with_notes();
    desk.set_sheet(SHEET);
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    assert_eq!((desk.sheet(), desk.asking()), (None, 0));

    let stamp = desk.stamp();
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, WELCOME), None);
    let open = desk.sheet().unwrap();
    assert_eq!((open.request.id, open.request.pid, open.focus), (1, 5, Focus::Deny));
    assert_eq!(open.request.path.as_str(), "/docs/welcome.txt");
    assert_eq!(desk.asking(), 1);
    assert_ne!(desk.stamp(), stamp, "there is something to draw");
    // The guard does not begin before the sheet's frame is on the screen.
    assert!(!desk.guard_pending());
    desk.guard_from(0, &mut copies);
    assert!(copies.is_empty());

    assert_eq!(frame(&mut desk, &mut copies), [BAR_TRUSTED, PROMPT, SHEET_DENY]);
    assert!(desk.guard_pending());
    assert_eq!(desk.wake(), None);
    desk.guard_from(1000, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:GUARD request=1 state=on"]);
    assert!(!desk.guard_pending());
    assert_eq!(desk.wake(), Some(1000 + GUARD_MS));
    // It begins once.
    desk.guard_from(1200, &mut copies);
    desk.tick(1499, &mut copies);
    assert!(copies.is_empty());
    desk.tick(1500, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:GUARD request=1 state=off dropped=0"]);
    assert_eq!(desk.wake(), None);
    desk.tick(9000, &mut copies);
    // A frame that shows the same sheet says nothing.
    assert!(frame(&mut desk, &mut copies).is_empty());
}

#[test]
fn the_sheet_s_keys_move_the_focus_and_enter_answers_with_the_focused_button() {
    let (mut desk, mut copies) = answerable();
    let stamp = desk.stamp();
    assert_eq!(tap(&mut desk, RIGHT), None);
    assert_ne!(desk.stamp(), stamp);
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:SHEET request=1 pid=5 x=320 y=190 w=640 h=452 focus=allow"]);
    assert_eq!(desk.key(down(ENTER)), allow(1));
    // Notes did not get the press, so it gets no release.
    assert_eq!(desk.key(up(ENTER)), None);
    assert_eq!((desk.sheet(), desk.asking()), (None, 0));
    assert_eq!(desk.strip(), None, "the strip waits for permd");
    assert_eq!(frame(&mut desk, &mut copies), [BAR_QUIET, "SK:DESKTOP:CLOSED request=1 how=allow"]);

    desk.outcome(1, OUTCOME_GRANTED);
    let strip = desk.strip().unwrap();
    assert_eq!((strip.kind, strip.registry, strip.path.as_str()), (Kind::Allowed, ID_NOTES, "/docs/welcome.txt"));
    assert_eq!(desk.wake(), Some(GUARD_MS + STRIP_MS));
    desk.report(&Bar { grants: 1, ..Bar::default() }, None, &mut copies);
    assert_eq!(
        lines(&mut copies),
        [
            "SK:DESKTOP:BAR band=normal running=2 grants=1 crashes=0 asking=0 debug=0 app=-",
            "SK:DESKTOP:STRIP kind=allowed app=notes path=/docs/welcome.txt",
        ]
    );
    // The strip has its line once, and leaves after its time.
    desk.report(&Bar { grants: 1, ..Bar::default() }, None, &mut copies);
    assert!(copies.is_empty());
    desk.tick(GUARD_MS + STRIP_MS - 1, &mut copies);
    assert!(desk.strip().is_some());
    let stamp = desk.stamp();
    desk.tick(GUARD_MS + STRIP_MS, &mut copies);
    assert_eq!((desk.strip(), desk.wake()), (None, None));
    assert_ne!(desk.stamp(), stamp);
    assert!(copies.is_empty());
    // The frame without it says so, once.
    desk.report(&Bar { grants: 1, ..Bar::default() }, None, &mut copies);
    assert_eq!(lines(&mut copies), [STRIP_GONE]);
    desk.report(&Bar { grants: 1, ..Bar::default() }, None, &mut copies);
    assert!(copies.is_empty());
    // The keys are Notes' again.
    assert_eq!(desk.key(down(A)), Some(Effect::Key(5, down(A))));
}

#[test]
fn a_key_typed_before_the_guard_ended_does_nothing_and_is_counted() {
    let mut desk = asking();
    let mut copies = Copies::new("SK:DESKTOP");
    // Before the sheet's frame is out.
    assert_eq!(tap(&mut desk, RIGHT), None);
    assert_eq!(tap(&mut desk, ENTER), None);
    frame(&mut desk, &mut copies);
    desk.guard_from(100, &mut copies);
    // While the guard runs.
    assert_eq!(tap(&mut desk, SPACE), None);
    desk.tick(599, &mut copies);
    assert_eq!(tap(&mut desk, ESC), None);
    // A key that is read in the turn the guard ends in is dropped too.
    assert_eq!(desk.key(down(ENTER)), None);
    desk.tick(600, &mut copies);
    assert_eq!(lines(&mut copies).last().unwrap(), "SK:DESKTOP:GUARD request=1 state=off dropped=5");
    assert_eq!(desk.sheet().map(|open| open.focus), Some(Focus::Deny));
    // The Enter that is still down does nothing as a repeat, and its release
    // does nothing.
    assert_eq!(desk.key(event(ENTER, 0, STATE_REPEAT)), None);
    assert_eq!(desk.key(up(ENTER)), None);
    assert!(desk.sheet().is_some());
    // A new press answers.
    assert_eq!(desk.key(down(ENTER)), deny(1));
}

#[test]
fn enter_right_enter_in_one_write_drops_two_presses_wherever_the_frame_falls() {
    // Enter, Right and Enter, each pressed and let go, as the keyboard sends
    // them.
    const BYTES: [u8; 8] = [0x1C, 0x9C, 0xE0, 0x4D, 0xE0, 0xCD, 0x1C, 0x9C];
    // The first `read` bytes are taken before the sheet's frame is out, those
    // up to `waited` are found waiting when it is, and the others come while
    // the guard runs.
    for read in 1..=BYTES.len() {
        for waited in read..=BYTES.len() {
            let what = format!("{read} read, {waited} waited");
            let mut desk = with_notes();
            desk.set_sheet(SHEET);
            tap(&mut desk, F11);
            assert_eq!(desk.ask(1, 5, ID_NOTES, READ, WELCOME), None);
            assert_eq!((desk.front(), desk.sheet()), (Front::Launcher, None), "a request does not come to the front");
            let mut copies = Copies::new("SK:DESKTOP");
            frame(&mut desk, &mut copies);

            for byte in &BYTES[..read] {
                assert_eq!(desk.byte(*byte), None, "{what}");
            }
            assert_eq!(desk.front(), Front::App(5), "{what}: the first Enter shows Notes");
            let mut log = frame(&mut desk, &mut copies);
            for byte in &BYTES[read..waited] {
                assert_eq!(desk.byte(*byte), None, "{what}");
            }
            desk.guard_from(1000, &mut copies);
            for byte in &BYTES[waited..] {
                assert_eq!(desk.byte(*byte), None, "{what}");
            }
            desk.tick(1000 + GUARD_MS, &mut copies);
            log.extend(frame(&mut desk, &mut copies));

            assert_eq!(log.last().unwrap(), "SK:DESKTOP:GUARD request=1 state=off dropped=2", "{what}");
            assert!(log.contains(&PROMPT.to_string()) && log.contains(&SHEET_DENY.to_string()), "{what}");
            assert!(!log.iter().any(|line| line.contains("focus=allow") || line.contains("CLOSED")), "{what}");
            let open = desk.sheet().unwrap();
            assert_eq!((open.request.id, open.focus, desk.asking()), (1, Focus::Deny, 1), "{what}");
            // The same keys typed after the guard do answer.
            assert_eq!(tap(&mut desk, RIGHT), None);
            assert_eq!(desk.key(down(ENTER)), allow(1), "{what}");
        }
    }
}

#[test]
fn f12_covers_the_sheet_and_leaving_the_workbench_shows_the_request_again_as_new() {
    let (mut desk, mut copies) = answerable();
    assert_eq!(tap(&mut desk, RIGHT), None);
    assert_eq!(tap(&mut desk, F12), None);
    assert_eq!((desk.front(), desk.sheet(), desk.asking()), (Front::Workbench, None, 1));
    assert_eq!(
        frame(&mut desk, &mut copies),
        ["SK:DESKTOP:FRONT view=workbench pid=4 name=workbench", "SK:DESKTOP:CLOSED request=1 how=covered"]
    );
    // The Workbench has the keys, and none of them answers.
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Key(BENCH, down(ENTER))));
    assert_eq!(desk.key(up(ENTER)), Some(Effect::Key(BENCH, up(ENTER))));
    assert_eq!(desk.asking(), 1);

    desk.leave(BENCH);
    let open = desk.sheet().unwrap();
    assert_eq!((desk.front(), open.request.id, open.focus), (Front::App(5), 1, Focus::Deny));
    // The bar's line is the one it had before the Workbench covered it.
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:FRONT view=app pid=5 name=notes", PROMPT, SHEET_DENY]);
    // And the guard is on again.
    assert!(desk.guard_pending());
    assert_eq!(tap(&mut desk, ENTER), None);
    desk.guard_from(2000, &mut copies);
    desk.tick(2000 + GUARD_MS, &mut copies);
    assert_eq!(
        lines(&mut copies),
        ["SK:DESKTOP:GUARD request=1 state=on", "SK:DESKTOP:GUARD request=1 state=off dropped=1"]
    );
}

#[test]
fn f11_covers_the_sheet_too_and_the_row_says_that_the_app_asks() {
    let (mut desk, mut copies) = answerable();
    assert_eq!(tap(&mut desk, F11), None);
    assert_eq!((desk.front(), desk.sheet(), desk.asking()), (Front::Launcher, None, 1));
    assert_eq!(
        frame(&mut desk, &mut copies),
        [
            "SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=asks",
            ROWS[1],
            ROWS[2],
            ROWS[3],
            "SK:DESKTOP:LAUNCHER rows=4 sel=0 focus=list details=0 filter=0",
            "SK:DESKTOP:FRONT view=launcher pid=0 name=-",
            "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=1 debug=0 app=-",
            "SK:DESKTOP:CLOSED request=1 how=covered",
        ]
    );
    // Enter on the row of an app that asks shows it, and with it its sheet.
    assert_eq!(tap(&mut desk, ENTER), None);
    assert_eq!(desk.front(), Front::App(5));
    assert_eq!(desk.sheet().map(|open| (open.request.id, open.focus)), Some((1, Focus::Deny)));
    assert_eq!(
        frame(&mut desk, &mut copies),
        ["SK:DESKTOP:FRONT view=app pid=5 name=notes", BAR_TRUSTED, PROMPT, SHEET_DENY]
    );
}

#[test]
fn a_request_of_an_app_that_is_not_in_front_waits_and_is_counted() {
    let mut desk = with_two();
    desk.set_sheet(SHEET);
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, WELCOME), None);
    assert_eq!((desk.sheet(), desk.asking()), (None, 1));
    assert_eq!(desk.launcher().tile_of(5).map(|tile| tile.asking), Some(1));
    // Ticker, which is in front, has the keys.
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Key(6, down(ENTER))));
    assert_eq!(desk.key(up(ENTER)), Some(Effect::Key(6, up(ENTER))));
    let lines = report(&mut desk, &Bar::default(), None);
    assert!(
        lines.contains(&"SK:DESKTOP:BAR band=normal running=3 grants=0 crashes=0 asking=1 debug=0 app=-".to_string())
    );
    assert!(!lines.iter().any(|line| line.contains("PROMPT") || line.contains("SHEET")));
    // The person switches to Notes: now it is asked.
    tap(&mut desk, F9);
    assert_eq!(desk.front(), Front::App(5));
    assert_eq!(desk.sheet().map(|open| open.request.id), Some(1));
    assert_eq!(desk.launcher().tile_of(5).map(|tile| tile.asking), Some(1));
}

#[test]
fn deny_shows_the_strip_at_once_and_esc_denies_whatever_has_the_focus() {
    for key in [ENTER, SPACE, ESC] {
        let (mut desk, mut copies) = answerable();
        if key == ESC {
            tap(&mut desk, RIGHT);
        }
        assert_eq!(desk.key(down(key)), deny(1));
        let strip = desk.strip().unwrap();
        assert_eq!((strip.kind, strip.registry, strip.path.as_str()), (Kind::Denied, ID_NOTES, "/docs/welcome.txt"));
        assert_eq!(
            frame(&mut desk, &mut copies),
            [
                BAR_QUIET,
                "SK:DESKTOP:CLOSED request=1 how=deny",
                "SK:DESKTOP:STRIP kind=denied app=notes path=/docs/welcome.txt",
            ]
        );
        // Nothing is waited for: a result or a cancel that comes all the
        // same changes nothing.
        desk.outcome(1, OUTCOME_GRANTED);
        desk.cancel(1);
        assert_eq!(desk.strip().map(|strip| strip.kind), Some(Kind::Denied));
        assert!(frame(&mut desk, &mut copies).is_empty());
    }
}

#[test]
fn after_allow_the_strip_says_what_permd_made_of_it() {
    for (end, kind, word) in [
        (Some(OUTCOME_GRANTED), Kind::Allowed, "allowed"),
        (Some(OUTCOME_NO_FILE), Kind::NoFile, "no-file"),
        (Some(77), Kind::Failed, "failed"),
        // A `Cancel` in the place of the result.
        (None, Kind::Failed, "failed"),
    ] {
        let (mut desk, mut copies) = answerable();
        tap(&mut desk, TAB);
        assert_eq!(desk.key(down(SPACE)), allow(1));
        frame(&mut desk, &mut copies);
        assert_eq!(desk.strip(), None);
        match end {
            Some(outcome) => desk.outcome(1, outcome),
            None => desk.cancel(1),
        }
        assert_eq!(desk.strip().map(|strip| strip.kind), Some(kind));
        assert_eq!(
            frame(&mut desk, &mut copies),
            [format!("SK:DESKTOP:STRIP kind={word} app=notes path=/docs/welcome.txt")]
        );
        // It came once.
        desk.outcome(1, OUTCOME_GRANTED);
        assert_eq!(desk.strip().map(|strip| strip.kind), Some(kind));
    }
}

#[test]
fn a_cancel_closes_the_sheet_and_the_keys_are_the_app_s_again() {
    let (mut desk, mut copies) = answerable();
    desk.cancel(1);
    assert_eq!((desk.sheet(), desk.asking(), desk.strip()), (None, 0, None));
    assert_eq!(desk.launcher().tile_of(5).map(|tile| tile.asking), Some(0));
    assert_eq!(frame(&mut desk, &mut copies), [BAR_QUIET, "SK:DESKTOP:CLOSED request=1 how=cancel"]);
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Key(5, down(ENTER))));
}

#[test]
fn new_prompt_channels_close_the_sheet_and_forget_every_request() {
    let (mut desk, mut copies) = answerable();
    assert_eq!(desk.ask(2, 5, ID_NOTES, READ, SECOND), None);
    // A request of a program without a tile is counted, and never shown.
    assert_eq!(desk.ask(3, 9, ID_TICKER, READ, WELCOME), None);
    assert_eq!(desk.asking(), 3);
    desk.reset();
    assert_eq!((desk.sheet(), desk.asking(), desk.strip()), (None, 0, None));
    assert_eq!(desk.launcher().tile_of(5).map(|tile| tile.asking), Some(0));
    assert_eq!(frame(&mut desk, &mut copies), [BAR_QUIET, "SK:DESKTOP:CLOSED request=1 how=cancel"]);
    // No key answers a request of the old channel.
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Key(5, down(ENTER))));
    assert_eq!(desk.key(up(ENTER)), Some(Effect::Key(5, up(ENTER))));
    // The numbers start again: request 1 of the new channel is a new sheet.
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, SECOND), None);
    assert_eq!(
        frame(&mut desk, &mut copies),
        [BAR_TRUSTED, "SK:DESKTOP:PROMPT app=notes path=/docs/second.txt action=read", SHEET_DENY]
    );
    assert!(desk.guard_pending());
}

#[test]
fn a_request_that_was_allowed_on_a_channel_that_is_gone_has_failed() {
    let (mut desk, mut copies) = answerable();
    tap(&mut desk, RIGHT);
    assert_eq!(desk.key(down(ENTER)), allow(1));
    frame(&mut desk, &mut copies);
    desk.reset();
    assert_eq!(desk.strip().map(|strip| strip.kind), Some(Kind::Failed));
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:STRIP kind=failed app=notes path=/docs/welcome.txt"]);
}

#[test]
fn the_next_request_of_the_app_is_a_new_sheet_with_a_guard_of_its_own() {
    let (mut desk, mut copies) = answerable();
    assert_eq!(desk.ask(2, 5, ID_NOTES, READ, SECOND), None);
    assert_eq!(desk.sheet().map(|open| open.request.id), Some(1), "one sheet at a time");
    assert_eq!(
        frame(&mut desk, &mut copies),
        ["SK:DESKTOP:BAR band=trusted running=2 grants=0 crashes=0 asking=2 debug=0 app=notes"]
    );
    desk.at(700);
    assert_eq!(desk.key(down(ENTER)), deny(1));
    assert_eq!(desk.key(up(ENTER)), None);
    assert_eq!(desk.sheet().map(|open| (open.request.id, open.focus)), Some((2, Focus::Deny)));
    // An Enter typed twice does not answer the second request.
    assert_eq!(tap(&mut desk, ENTER), None);
    assert_eq!(
        frame(&mut desk, &mut copies),
        [
            BAR_TRUSTED,
            "SK:DESKTOP:CLOSED request=1 how=deny",
            "SK:DESKTOP:PROMPT app=notes path=/docs/second.txt action=read",
            "SK:DESKTOP:SHEET request=2 pid=5 x=320 y=190 w=640 h=452 focus=deny",
            "SK:DESKTOP:STRIP kind=denied app=notes path=/docs/welcome.txt",
        ]
    );
    desk.guard_from(800, &mut copies);
    assert_eq!(desk.wake(), Some(800 + GUARD_MS), "the guard ends before the strip does");
    desk.tick(800 + GUARD_MS, &mut copies);
    assert_eq!(
        lines(&mut copies),
        ["SK:DESKTOP:GUARD request=2 state=on", "SK:DESKTOP:GUARD request=2 state=off dropped=1"]
    );
    assert_eq!(desk.wake(), Some(700 + STRIP_MS));
}

#[test]
fn a_request_that_cannot_be_kept_or_shown_whole_is_denied_at_once() {
    let mut desk = with_notes();
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, b"/docs/../secret.txt"), deny(1));
    assert_eq!(desk.ask(2, 5, ID_NOTES, READ, b"docs/welcome.txt"), deny(2));
    assert_eq!(desk.ask(3, 5, ID_NOTES, 9, WELCOME), deny(3));
    assert_eq!((desk.sheet(), desk.asking(), desk.strip()), (None, 0, None));
    // Sixteen are kept; they are of programs without a tile, so none is
    // shown.
    for id in 0..16 {
        assert_eq!(desk.ask(10 + id, 100 + id, ID_TICKER, READ, WELCOME), None);
    }
    assert_eq!(desk.ask(99, 5, ID_NOTES, READ, WELCOME), deny(99));
    assert_eq!((desk.sheet(), desk.asking()), (None, 16));
}

#[test]
fn a_sheet_that_opened_and_closed_between_two_frames_has_no_line() {
    let mut desk = with_notes();
    desk.set_sheet(SHEET);
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, WELCOME), None);
    assert!(desk.sheet().is_some());
    desk.cancel(1);
    assert!(frame(&mut desk, &mut copies).is_empty());
    assert!(!desk.guard_pending());
    // Its guard is gone with it.
    assert_eq!(desk.key(down(A)), Some(Effect::Key(5, down(A))));
}

#[test]
fn a_start_that_failed_and_a_window_that_could_not_be_made_have_a_strip() {
    let mut desk = started();
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
    desk.at(1000);
    desk.start_failed(ID_NOTES);
    let strip = desk.strip().unwrap();
    assert_eq!((strip.kind, strip.registry, strip.path.as_str()), (Kind::StartFailed, ID_NOTES, ""));
    assert_eq!(desk.wake(), Some(1000 + STRIP_MS));
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:STRIP kind=start-failed app=notes path=-"]);

    let mut desk = with_notes();
    desk.surface_failed(77);
    assert_eq!(desk.strip(), None, "a program without a tile");
    desk.surface_failed(5);
    let lines = report(&mut desk, &Bar::default(), None);
    assert_eq!(lines.last().map(String::as_str), Some("SK:DESKTOP:STRIP kind=failed app=notes path=-"));
}

#[test]
fn the_strip_has_no_line_while_the_workbench_is_in_front() {
    let (mut desk, mut copies) = answerable();
    assert_eq!(desk.key(down(ESC)), deny(1));
    tap(&mut desk, F12);
    assert_eq!(
        frame(&mut desk, &mut copies),
        ["SK:DESKTOP:FRONT view=workbench pid=4 name=workbench", "SK:DESKTOP:CLOSED request=1 how=deny"]
    );
    // It is still there when the Workbench leaves, and has its line then.
    desk.leave(BENCH);
    assert_eq!(
        frame(&mut desk, &mut copies),
        [
            "SK:DESKTOP:FRONT view=app pid=5 name=notes",
            BAR_QUIET,
            "SK:DESKTOP:STRIP kind=denied app=notes path=/docs/welcome.txt",
        ]
    );
}

#[test]
fn a_strip_that_had_its_line_has_one_more_when_it_is_shown_no_longer() {
    const DENIED: &str = "SK:DESKTOP:STRIP kind=denied app=notes path=/docs/welcome.txt";
    // It ends under the Workbench: the line comes with the frame that shows
    // the app again, and comes once.
    let (mut desk, mut copies) = answerable();
    assert_eq!(desk.key(down(ESC)), deny(1));
    assert_eq!(strip_lines(frame(&mut desk, &mut copies)), [DENIED]);
    tap(&mut desk, F12);
    desk.tick(1_000_000, &mut copies);
    assert_eq!(desk.strip(), None);
    assert!(strip_lines(frame(&mut desk, &mut copies)).is_empty());
    desk.leave(BENCH);
    assert_eq!(strip_lines(frame(&mut desk, &mut copies)), [STRIP_GONE]);
    assert!(frame(&mut desk, &mut copies).is_empty());

    // One that came and went under the Workbench had no line, and has none.
    let (mut desk, mut copies) = answerable();
    assert_eq!(desk.key(down(ESC)), deny(1));
    tap(&mut desk, F12);
    frame(&mut desk, &mut copies);
    desk.tick(1_000_000, &mut copies);
    desk.leave(BENCH);
    assert!(strip_lines(frame(&mut desk, &mut copies)).is_empty());

    // A strip that takes the place of another has its own line, and no
    // line says that the first is gone.
    let mut desk = with_notes();
    let mut copies = Copies::new("SK:DESKTOP");
    desk.surface_failed(5);
    let first = strip_lines(frame(&mut desk, &mut copies));
    assert_eq!(first, ["SK:DESKTOP:STRIP kind=failed app=notes path=-"]);
    desk.surface_failed(5);
    assert_eq!(strip_lines(frame(&mut desk, &mut copies)), first);
}

#[test]
fn the_strip_of_a_grant_ends_when_the_workbench_comes_to_the_front() {
    const ALLOWED: &str = "SK:DESKTOP:STRIP kind=allowed app=notes path=/docs/welcome.txt";
    // It says what Notes can read, and the Workbench is where that is taken
    // back: a person who returns from there within the strip's time must not
    // read it still.
    let (mut desk, mut copies) = answerable();
    tap(&mut desk, RIGHT);
    assert_eq!(desk.key(down(ENTER)), allow(1));
    desk.key(up(ENTER));
    desk.outcome(1, OUTCOME_GRANTED);
    assert_eq!(strip_lines(frame(&mut desk, &mut copies)), [ALLOWED]);
    let stamp = desk.stamp();
    tap(&mut desk, F12);
    assert_eq!((desk.strip(), desk.wake()), (None, None));
    assert_ne!(desk.stamp(), stamp);
    desk.leave(BENCH);
    assert_eq!(strip_lines(frame(&mut desk, &mut copies)), [STRIP_GONE]);
    // A strip that says something else stays its time under the Workbench:
    // `the_strip_has_no_line_while_the_workbench_is_in_front`.

    // The answer of `permd` that comes while the Workbench is in front makes
    // no such strip either. That a file is not there is still said.
    for (outcome, kind) in [(OUTCOME_GRANTED, None), (OUTCOME_NO_FILE, Some(Kind::NoFile))] {
        let (mut desk, mut copies) = answerable();
        tap(&mut desk, RIGHT);
        assert_eq!(desk.key(down(ENTER)), allow(1));
        desk.key(up(ENTER));
        tap(&mut desk, F12);
        desk.outcome(1, outcome);
        assert_eq!(desk.strip().map(|strip| strip.kind), kind);
        desk.leave(BENCH);
        assert_eq!(strip_lines(frame(&mut desk, &mut copies)).len(), usize::from(kind.is_some()));
    }
}

#[test]
fn nothing_reaches_an_app_while_its_sheet_is_open() {
    let mut desk = with_notes();
    desk.set_sheet(SHEET);
    assert_eq!(desk.key(down(A)), Some(Effect::Key(5, down(A))));
    assert_eq!(desk.ask(1, 5, ID_NOTES, READ, WELCOME), None);
    // Not even the release of the key Notes has the press of.
    assert_eq!(desk.key(up(A)), None);
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    desk.guard_from(0, &mut copies);
    desk.tick(GUARD_MS, &mut copies);
    for key in [A, DOWN, u32::from(b'y'), F9] {
        assert_eq!(tap(&mut desk, key), None);
    }
    // Alt+Tab is the desktop's, and is not a Tab of the sheet.
    assert_eq!(desk.key(event(TAB, ALT, STATE_DOWN)), None);
    assert_eq!(desk.key(up(TAB)), None);
    assert_eq!((desk.front(), desk.sheet().map(|open| open.focus)), (Front::App(5), Some(Focus::Deny)));
    // Contrast+ is switched with a sheet open as without.
    assert_eq!(desk.key(event(F12, CTRL, STATE_DOWN)), Some(Effect::Theme));
    assert!(desk.sheet().is_some());
}

#[test]
fn an_app_that_ends_takes_its_sheet_off_the_screen() {
    let (mut desk, mut copies) = answerable();
    desk.gone(5, false);
    assert_eq!((desk.front(), desk.sheet()), (Front::Launcher, None));
    assert_eq!(desk.asking(), 1, "until permd takes the request back");
    let lines = frame(&mut desk, &mut copies);
    assert!(lines.contains(&"SK:DESKTOP:CLOSED request=1 how=covered".to_string()));
    assert!(
        lines.contains(&"SK:DESKTOP:BAR band=normal running=1 grants=0 crashes=0 asking=1 debug=0 app=-".to_string())
    );
    // The launcher's Enter starts Notes anew and answers nothing.
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
    desk.cancel(1);
    assert_eq!(desk.asking(), 0);
}

#[test]
fn a_program_is_made_one_surface_whatever_becomes_of_it() {
    let mut desk = with_notes();
    assert!(desk.surface_asked(5));
    // A second `CreateSurface` is ignored.
    assert!(!desk.surface_asked(5));
    // The surface could not be sent, as when the program reads nothing of
    // its window or has closed it: the strip says that it has none, and it
    // is made no other, however often it asks.
    desk.surface_unsent(5);
    assert!(!desk.surface_asked(5));
    assert_eq!(desk.strip().map(|strip| (strip.kind, strip.registry)), Some((Kind::Failed, ID_NOTES)));
    // Each program is asked about by itself, and one without a window is made none.
    assert!(desk.surface_asked(BENCH));
    assert!(!desk.surface_asked(77));

    // A program that is started again is another program.
    desk.gone(5, false);
    assert!(desk.client(6, ID_NOTES));
    assert!(desk.surface_asked(6));
}
