//! The Workbench's model (docs/12 sections 8.7 and 9.5, docs/05 section
//! 3.2): what it shows of the kernel's and `permd`'s lists, where its keys
//! go, and the text copies of its frames.

use sk_desk::bench::{Act, Bench, Button, EVENTS, Focus, GRANT_LINES, GRANTS, Sort};
use sk_desk::copies::Copies;
use sk_desk::keys::KeyEvent;
use stillkey_abi::diag::{
    AUDIT_ASKED, AUDIT_GRANTED, AuditRecord, CLASS_APP, CLASS_SYSTEM, CRASH_HAS_REGISTERS, CrashRecord, GRANT_ACTIVE,
    GRANT_RELEASED, GRANT_REVOKED, GrantRecord, ProcessRecord, STATE_ALIVE, STATE_CRASHED, STATE_ENDED, STATE_EXITED,
    Totals,
};
use stillkey_abi::keys::{
    BACKSPACE, DOWN, END, ENTER, ESC, HOME, LEFT, PAGE_DOWN, PAGE_UP, RIGHT, SHIFT, SPACE, STATE_DOWN, STATE_REPEAT,
    STATE_UP, TAB, UP,
};

const INIT: u64 = 1;
const PERMD: u64 = 2;
const DESKTOP: u64 = 3;
const BENCH: u64 = 4;
const NOTES: u64 = 5;
const TICKER: u64 = 6;

const WELCOME: &str = "read /docs/welcome.txt";
const SECOND: &str = "read /docs/second.txt";

fn field<const N: usize>(text: &str) -> [u8; N] {
    let mut bytes = [0u8; N];
    bytes[..text.len()].copy_from_slice(text.as_bytes());
    bytes
}

fn process(pid: u64, name: &str, class: u32, state: u32) -> ProcessRecord {
    ProcessRecord { pid, parent: 1, class, state, threads: 1, name: field(name), ..ProcessRecord::default() }
}

fn grant(id: u64, pid: u64, state: u32, revoked_ms: u64, label: &str) -> GrantRecord {
    GrantRecord {
        id,
        grantee_pid: pid,
        creator_pid: PERMD,
        created_ms: 131_000,
        ended_ms: if state == GRANT_ACTIVE { 0 } else { 240_000 },
        revoked_ms,
        state,
        rights: 1,
        actor: 0,
        handles: u32::from(state == GRANT_ACTIVE),
        uses: 0,
        action: 1,
        target: 0,
        label: field(label),
    }
}

fn crash(seq: u64, pid: u64, name: &str) -> CrashRecord {
    CrashRecord {
        seq,
        time_ms: 230_000,
        pid,
        rip: 0x40_1234,
        addr: 0,
        image_offset: 0x1234,
        error: 6,
        vector: 14,
        flags: CRASH_HAS_REGISTERS,
        name: field(name),
        ..CrashRecord::default()
    }
}

/// What the kernel and `permd` say at one moment.
#[derive(Clone, Default)]
struct World {
    now_ms: u64,
    processes: Vec<ProcessRecord>,
    grants: Vec<GrantRecord>,
    /// The grants `permd` lists: those it can take back.
    held: Vec<u64>,
    /// The requests that wait: id, PID, path.
    waiting: Vec<(u64, u64, &'static str)>,
    crashes: Vec<CrashRecord>,
}

impl World {
    /// The desktop's four programs and Notes, which reads one file.
    fn walk() -> World {
        World {
            now_ms: 140_000,
            processes: vec![
                process(INIT, "init", CLASS_SYSTEM, STATE_ALIVE),
                process(PERMD, "permd", CLASS_SYSTEM, STATE_ALIVE),
                process(DESKTOP, "desktop", CLASS_SYSTEM, STATE_ALIVE),
                process(BENCH, "workbench", CLASS_SYSTEM, STATE_ALIVE),
                process(NOTES, "notes", CLASS_APP, STATE_ALIVE),
            ],
            grants: vec![grant(1, NOTES, GRANT_ACTIVE, 0, WELCOME)],
            held: vec![1],
            ..World::default()
        }
    }

    /// The same with Ticker, and Notes reading two files.
    fn two() -> World {
        let mut world = World::walk();
        world.processes.push(process(TICKER, "ticker", CLASS_APP, STATE_ALIVE));
        world.grants.push(grant(2, NOTES, GRANT_ACTIVE, 0, SECOND));
        world.held.push(2);
        world
    }

    fn of(&mut self, pid: u64) -> &mut ProcessRecord {
        self.processes.iter_mut().find(|record| record.pid == pid).expect("no such process")
    }

    /// One look of the Workbench at everything, in the order it reads.
    fn show(&self, bench: &mut Bench) {
        bench.begin(self.now_ms);
        self.processes.iter().for_each(|record| bench.process(record));
        bench.listed();
        self.grants.iter().for_each(|record| bench.grant(record));
        self.held.iter().for_each(|&id| bench.held(id));
        self.waiting.iter().for_each(|&(id, pid, path)| bench.waiting(id, pid, path.as_bytes()));
        self.crashes.iter().for_each(|record| bench.crash(record));
        let alive = self.processes.iter().filter(|record| record.state == STATE_ALIVE).count() as u32;
        bench.totals(&Totals {
            uptime_ms: self.now_ms,
            total_pages: 65_536,
            free_pages: 60_000,
            processes: alive,
            crashes: self.crashes.len() as u32,
            ..Totals::default()
        });
        bench.end();
    }

    /// A Workbench that came to the front over the program `pid` and looked.
    fn opened(&self, pid: u64) -> Bench {
        let mut bench = Bench::new(false);
        bench.front(pid);
        self.show(&mut bench);
        bench
    }
}

fn press_with(bench: &mut Bench, key: u32, mods: u32) -> Act {
    bench.key(KeyEvent { key, mods, state: STATE_DOWN })
}

fn press(bench: &mut Bench, key: u32) -> Act {
    press_with(bench, key, 0)
}

fn letter(bench: &mut Bench, ch: char) -> Act {
    press(bench, ch as u32)
}

fn selected(bench: &Bench) -> Option<u64> {
    bench.selected().map(|row| row.pid)
}

fn where_keys_go(bench: &Bench) -> (Focus, Button) {
    (bench.focus(), bench.button())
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

/// What the report of the frame `seq` adds to the log.
fn report(bench: &mut Bench, copies: &mut Copies, seq: u32) -> Vec<String> {
    told(bench, copies, seq, true)
}

/// The lines of a frame, for a Workbench the kernel gave the registers of the
/// crash on its sheet, or did not.
fn told(bench: &mut Bench, copies: &mut Copies, seq: u32, given: bool) -> Vec<String> {
    let shown = 0..bench.grants().len().min(GRANT_LINES);
    bench.report(seq, copies, given, shown);
    lines(copies)
}

const HEADER: &str = "SK:WORKBENCH:HEADER";
const VIEW: &str = "SK:WORKBENCH:VIEW";
const GRANT: &str = "SK:WORKBENCH:GRANT";
const MORE: &str = "SK:WORKBENCH:MORE";

// ---- The selection --------------------------------------------------------

#[test]
fn the_workbench_opens_on_the_program_that_was_in_front() {
    let world = World::walk();
    let mut bench = world.opened(NOTES);
    assert_eq!(selected(&bench), Some(NOTES));
    assert_eq!(bench.row_count(), 5);

    // Nothing was in front, or a program that is in no row: the selection
    // stays.
    for pid in [0, 99] {
        bench.covered();
        bench.front(pid);
        world.show(&mut bench);
        assert_eq!(selected(&bench), Some(NOTES));
    }
    bench.covered();
    bench.front(BENCH);
    world.show(&mut bench);
    assert_eq!(selected(&bench), Some(BENCH));

    // Without a selection it is the first row.
    assert_eq!(selected(&world.opened(0)), Some(INIT));
    assert_eq!(selected(&Bench::new(false)), None);
}

#[test]
fn a_program_that_was_started_since_the_last_look_is_selected_when_it_is_listed() {
    let mut world = World::walk();
    let mut bench = world.opened(0);
    bench.covered();
    world.processes.push(process(TICKER, "ticker", CLASS_APP, STATE_ALIVE));
    bench.front(TICKER);
    assert_eq!(selected(&bench), Some(INIT));
    world.show(&mut bench);
    assert_eq!(selected(&bench), Some(TICKER));
}

#[test]
fn the_table_is_walked_by_row() {
    let world = World::two();
    let mut bench = world.opened(0);
    bench.set_page(2);
    assert_eq!(press(&mut bench, UP), Act::Nothing);
    assert_eq!(press(&mut bench, DOWN), Act::Changed);
    assert_eq!(selected(&bench), Some(PERMD));
    assert_eq!(press(&mut bench, END), Act::Changed);
    assert_eq!((selected(&bench), bench.top()), (Some(TICKER), 4));
    assert_eq!(press(&mut bench, DOWN), Act::Nothing);
    assert_eq!(press(&mut bench, HOME), Act::Changed);
    assert_eq!((selected(&bench), bench.top()), (Some(INIT), 0));
    assert_eq!(press(&mut bench, PAGE_DOWN), Act::Changed);
    assert_eq!((selected(&bench), bench.top()), (Some(DESKTOP), 1));
    assert_eq!(press(&mut bench, PAGE_UP), Act::Changed);
    assert_eq!(selected(&bench), Some(INIT));

    // A key that is held goes on; a key that goes up does nothing.
    assert_eq!(bench.key(KeyEvent { key: DOWN, mods: 0, state: STATE_REPEAT }), Act::Changed);
    assert_eq!(bench.key(KeyEvent { key: DOWN, mods: 0, state: STATE_UP }), Act::Nothing);
    assert_eq!(selected(&bench), Some(PERMD));
}

#[test]
fn what_is_known_of_one_process_is_not_shown_for_the_next() {
    let world = World::two();
    let mut bench = world.opened(NOTES);
    assert_eq!(bench.grants().len(), 2);
    // Ticker is selected, and until the next look nothing is known of what
    // it may reach: a revoke would be of a grant of Notes.
    assert_eq!(press(&mut bench, DOWN), Act::Changed);
    assert_eq!(selected(&bench), Some(TICKER));
    assert!(bench.grants().is_empty());
    assert_eq!(letter(&mut bench, 'r'), Act::Nothing);
    world.show(&mut bench);
    assert!(bench.grants().is_empty());
}

#[test]
fn s_sorts_and_the_selection_stays_on_its_process() {
    let mut world = World::two();
    world.of(DESKTOP).shared_pages = 4000;
    world.of(NOTES).heap_pages = 63;
    world.of(NOTES).shared_pages = 937;
    let mut bench = world.opened(NOTES);
    let order =
        |bench: &Bench| -> Vec<u64> { (0..bench.row_count()).filter_map(|at| Some(bench.row(at)?.pid)).collect() };
    assert_eq!(bench.sort(), Sort::Launch);
    assert_eq!(order(&bench), [INIT, PERMD, DESKTOP, BENCH, NOTES, TICKER]);

    assert_eq!(letter(&mut bench, 's'), Act::Changed);
    assert_eq!(bench.sort(), Sort::Name);
    assert_eq!(order(&bench), [DESKTOP, INIT, NOTES, PERMD, TICKER, BENCH]);
    assert_eq!((selected(&bench), bench.selected_place()), (Some(NOTES), Some(2)));

    // The most memory first, and the order of the start where it is equal.
    assert_eq!(letter(&mut bench, 'S'), Act::Changed);
    assert_eq!(bench.sort(), Sort::Memory);
    assert_eq!(order(&bench), [DESKTOP, NOTES, INIT, PERMD, BENCH, TICKER]);
    assert_eq!(bench.row(1).map(|row| row.kib()), Some(4000));
    world.show(&mut bench);
    assert_eq!(order(&bench), [DESKTOP, NOTES, INIT, PERMD, BENCH, TICKER]);

    assert_eq!(letter(&mut bench, 's'), Act::Changed);
    assert_eq!(bench.sort(), Sort::Launch);
    assert_eq!(selected(&bench), Some(NOTES));
}

#[test]
fn while_find_is_open_every_printable_key_is_text() {
    let world = World::two();
    let mut bench = world.opened(NOTES);
    assert_eq!(letter(&mut bench, '/'), Act::Changed);
    assert_eq!(bench.focus(), Focus::Find);
    // The first row whose name has the text: `init`, then `ticker`.
    assert_eq!(letter(&mut bench, 't'), Act::Changed);
    assert_eq!(selected(&bench), Some(INIT));
    assert_eq!(letter(&mut bench, 'I'), Act::Changed);
    assert_eq!((bench.find(), selected(&bench)), ("tI", Some(TICKER)));
    // No name has it: the selection stays. And `r`, `k` and `s` are text.
    for ch in ['r', 'k', 's'] {
        assert_eq!(letter(&mut bench, ch), Act::Changed);
    }
    assert_eq!((bench.find(), selected(&bench), bench.focus()), ("tIrks", Some(TICKER), Focus::Find));
    assert_eq!(bench.sort(), Sort::Launch);
    assert_eq!(press(&mut bench, BACKSPACE), Act::Changed);
    assert_eq!(bench.find(), "tIrk");
    assert_eq!(press(&mut bench, UP), Act::Nothing);
    // `Esc` closes it, and does not leave the Workbench.
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!((bench.focus(), selected(&bench)), (Focus::Table, Some(TICKER)));
}

#[test]
fn tab_goes_from_the_table_to_the_grants_to_the_crashes_and_back() {
    let world = World::walk();
    let mut bench = world.opened(NOTES);
    let mut seen = Vec::new();
    for _ in 0..3 {
        assert_eq!(press(&mut bench, TAB), Act::Changed);
        seen.push(bench.focus());
    }
    assert_eq!(seen, [Focus::Grants, Focus::Crashes, Focus::Table]);
    seen.clear();
    for _ in 0..3 {
        assert_eq!(press_with(&mut bench, TAB, SHIFT), Act::Changed);
        seen.push(bench.focus());
    }
    assert_eq!(seen, [Focus::Crashes, Focus::Grants, Focus::Table]);

    // `Esc` goes back one level, and only then to the desktop.
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.focus(), Focus::Grants);
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!(bench.focus(), Focus::Table);
    assert_eq!(press(&mut bench, ESC), Act::Leave);
}

// ---- What a row says -------------------------------------------------------

#[test]
fn a_look_leaves_the_keys_where_they_go() {
    let world = World::walk();
    let mut bench = world.opened(NOTES);
    for focus in [Focus::Grants, Focus::Crashes, Focus::Table] {
        press(&mut bench, TAB);
        world.show(&mut bench);
        assert_eq!(where_keys_go(&bench), (focus, Button::None));
    }
}

#[test]
fn a_row_says_where_its_process_is_in_its_life() {
    let mut world = World::two();
    world.processes.push(process(7, "faulter", CLASS_APP, STATE_CRASHED));
    world.processes.push(process(8, "hello", CLASS_APP, STATE_EXITED));
    world.processes.push(process(9, "imposter", CLASS_APP, STATE_ENDED));
    world.waiting.push((3, TICKER, "/docs/secret.txt"));
    let bench = world.opened(0);
    let words: Vec<(&str, &str)> =
        (0..bench.row_count()).filter_map(|at| bench.row(at)).map(|row| (row.name(), row.life().word())).collect();
    assert_eq!(
        words,
        [
            ("init", "Running"),
            ("permd", "Running"),
            ("desktop", "Running"),
            ("workbench", "Running"),
            ("notes", "Running"),
            ("ticker", "Asks"),
            ("faulter", "Crashed"),
            ("hello", "Exited"),
            ("imposter", "Ended"),
        ]
    );
}

#[test]
fn the_access_of_a_row_is_system_or_the_grants_that_are_active() {
    let mut world = World::two();
    world.grants[1] = grant(2, NOTES, GRANT_REVOKED, 150_000, SECOND);
    world.grants.push(grant(3, TICKER, GRANT_RELEASED, 0, SECOND));
    let bench = world.opened(0);
    let access = |pid: u64| {
        let row = (0..bench.row_count()).filter_map(|at| bench.row(at)).find(|row| row.pid == pid).expect("no row");
        row.access().as_str().to_string()
    };
    assert_eq!(access(INIT), "system");
    assert_eq!(access(BENCH), "system");
    assert_eq!(access(NOTES), "files:1");
    assert_eq!(access(TICKER), "none");
    assert_eq!(bench.counts().grants, 1);
}

#[test]
fn the_share_of_the_processor_is_that_of_the_last_second() {
    let mut world = World::walk();
    world.now_ms = 1000;
    world.of(NOTES).cpu_ticks = 100;
    let mut bench = world.opened(NOTES);
    assert_eq!(bench.selected().map(|row| row.cpu), Some(0));
    // 50 ticks of 10 ms in 1000 ms.
    world.now_ms = 2000;
    world.of(NOTES).cpu_ticks = 150;
    world.show(&mut bench);
    assert_eq!(bench.selected().map(|row| row.cpu), Some(50));
    // A look right after a key measures nothing new.
    world.now_ms = 2100;
    world.of(NOTES).cpu_ticks = 152;
    world.show(&mut bench);
    assert_eq!(bench.selected().map(|row| row.cpu), Some(50));
    world.now_ms = 3000;
    world.show(&mut bench);
    assert_eq!(bench.selected().map(|row| row.cpu), Some(2));
}

#[test]
fn the_events_are_kept_newest_first() {
    let mut bench = Bench::new(false);
    let event = |seq: u64, kind: u32| AuditRecord {
        seq,
        time_ms: seq * 1000,
        pid: NOTES,
        grant: 0,
        last_ms: 0,
        kind,
        actor: 0,
        reason: 0,
        count: 1,
        name: field("notes"),
        label_len: WELCOME.len() as u32,
        label: field(WELCOME),
    };
    bench.event(&event(1, AUDIT_ASKED));
    bench.event(&event(2, AUDIT_GRANTED));
    assert_eq!(bench.events().iter().map(|event| event.seq).collect::<Vec<_>>(), [2, 1]);
    for seq in 3..=10 {
        bench.event(&event(seq, AUDIT_ASKED));
    }
    assert_eq!(bench.events().len(), EVENTS);
    assert_eq!(bench.events().first().map(|event| event.seq), Some(10));
    assert_eq!(bench.events().last().map(|event| event.seq), Some(11 - EVENTS as u64));

    // The entries of the two rings come ring after ring, not in the order of their numbers. Those with
    // the highest numbers are kept, and one that comes again takes the place of what was kept of it.
    let mut bench = Bench::new(false);
    let seqs = |bench: &Bench| bench.events().iter().map(|event| event.seq).collect::<Vec<_>>();
    assert_eq!(bench.events_from(), 0);
    for seq in [2, 4, 6, 8, 10] {
        bench.event(&event(seq, AUDIT_ASKED));
    }
    // Fewer than the strip can show: every entry is asked for again.
    assert_eq!(bench.events_from(), 0);
    for seq in [12, 1, 3, 5, 7, 9, 11] {
        bench.event(&event(seq, AUDIT_ASKED));
    }
    assert_eq!(seqs(&bench), [12, 11, 10, 9, 8, 7]);
    // The entries from the oldest one kept are asked for: what is older can not come back.
    assert_eq!(bench.events_from(), 7);
    let mut again = event(9, AUDIT_ASKED);
    again.count = 4;
    bench.event(&again);
    bench.event(&event(3, AUDIT_ASKED));
    assert_eq!(seqs(&bench), [12, 11, 10, 9, 8, 7]);
    assert_eq!(bench.events().iter().map(|event| event.count).collect::<Vec<_>>(), [1, 1, 1, 4, 1, 1]);
}

// ---- Revoke (criterion 10) ------------------------------------------------

#[test]
fn r_with_one_active_grant_asks_at_once_and_enter_revokes_it() {
    let mut world = World::walk();
    let mut bench = world.opened(NOTES);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));
    assert_eq!(letter(&mut bench, 'r'), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Revoke, Button::Confirm));
    assert_eq!(bench.confirming().map(|grant| (grant.id, grant.path())), Some((1, "/docs/welcome.txt")));
    // The focus returns to where `R` was pressed, so one `Esc` leaves.
    assert_eq!(press(&mut bench, ENTER), Act::Revoke(1));
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));
    assert!(bench.confirming().is_none());

    world.grants[0] = grant(1, NOTES, GRANT_REVOKED, 220_000, WELCOME);
    world.held.clear();
    world.show(&mut bench);
    assert_eq!(bench.grants().first().map(|grant| (grant.word(), grant.revoked_ms)), Some(("Revoked", 220_000)));
    assert_eq!(press_with(&mut bench, 'R' as u32, SHIFT), Act::Nothing);
    assert_eq!(press(&mut bench, ESC), Act::Leave);
}

#[test]
fn r_with_two_active_grants_goes_to_the_first_and_revokes_the_one_picked() {
    let world = World::two();
    let mut bench = world.opened(NOTES);
    let mut copies = Copies::new("SK:WORKBENCH");
    let focused = |lines: &[String]| -> Vec<String> {
        lines.iter().filter(|line| line.starts_with(GRANT)).map(|line| line[GRANT.len()..].to_string()).collect()
    };
    let first = report(&mut bench, &mut copies, 1);
    assert_eq!(
        focused(&first),
        [
            " seq=1 pid=5 grant=1 state=Active revoked=0 focused=0 action=read path=/docs/welcome.txt",
            " seq=1 pid=5 grant=2 state=Active revoked=0 focused=0 action=read path=/docs/second.txt",
        ]
    );

    // No confirmation yet: which of the two is meant is not said.
    assert_eq!(letter(&mut bench, 'r'), Act::Changed);
    assert_eq!((where_keys_go(&bench), bench.grant_at()), ((Focus::Grants, Button::None), 0));
    assert_eq!(
        report(&mut bench, &mut copies, 2),
        [
            format!("{VIEW} seq=2 pid=5 name=notes state=Running access=files:2 focus=grants button=none"),
            format!("{GRANT} seq=2 pid=5 grant=1 state=Active revoked=0 focused=1 action=read path=/docs/welcome.txt"),
        ]
    );
    assert_eq!(press(&mut bench, UP), Act::Nothing);
    assert_eq!(press(&mut bench, DOWN), Act::Changed);
    assert_eq!(press(&mut bench, DOWN), Act::Nothing);
    assert_eq!(
        focused(&report(&mut bench, &mut copies, 3)),
        [
            " seq=3 pid=5 grant=1 state=Active revoked=0 focused=0 action=read path=/docs/welcome.txt",
            " seq=3 pid=5 grant=2 state=Active revoked=0 focused=1 action=read path=/docs/second.txt",
        ]
    );

    assert_eq!(letter(&mut bench, 'r'), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Revoke, Button::Confirm));
    assert_eq!(bench.confirming().map(|grant| grant.id), Some(2));
    assert_eq!(press(&mut bench, ENTER), Act::Revoke(2));
    assert_eq!((where_keys_go(&bench), bench.grant_at()), ((Focus::Grants, Button::None), 1));
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!(bench.focus(), Focus::Table);
    assert_eq!(press(&mut bench, ESC), Act::Leave);
}

#[test]
fn enter_on_a_focused_grant_asks_as_r_does() {
    let world = World::two();
    let mut bench = world.opened(NOTES);
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.focus(), Focus::Grants);
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Revoke, Button::Confirm));
    assert_eq!(bench.confirming().map(|grant| grant.id), Some(1));
}

#[test]
fn a_confirmation_keeps_on_esc_and_on_its_keeping_button() {
    let world = World::walk();
    let mut bench = world.opened(NOTES);
    let button = |bench: &mut Bench, key: u32| (press(bench, key), bench.button());

    letter(&mut bench, 'r');
    // The acting button is on the left, the keeping one on the right.
    assert_eq!(button(&mut bench, LEFT), (Act::Nothing, Button::Confirm));
    assert_eq!(button(&mut bench, RIGHT), (Act::Changed, Button::Keep));
    assert_eq!(button(&mut bench, RIGHT), (Act::Nothing, Button::Keep));
    assert_eq!(button(&mut bench, TAB), (Act::Changed, Button::Confirm));
    assert_eq!(button(&mut bench, TAB), (Act::Changed, Button::Keep));
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));

    letter(&mut bench, 'r');
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));

    // No other key acts on it, a held `Enter` does not, and Space does.
    letter(&mut bench, 'r');
    for key in ['r' as u32, 'k' as u32, 'y' as u32, UP, DOWN, HOME] {
        assert_eq!(press(&mut bench, key), Act::Nothing);
    }
    assert_eq!(bench.key(KeyEvent { key: ENTER, mods: 0, state: STATE_REPEAT }), Act::Nothing);
    assert_eq!(where_keys_go(&bench), (Focus::Revoke, Button::Confirm));
    assert_eq!(press(&mut bench, SPACE), Act::Revoke(1));
}

#[test]
fn only_an_active_grant_that_permd_lists_is_revoked() {
    let mut world = World::two();
    world.grants[0] = grant(1, NOTES, GRANT_REVOKED, 150_000, WELCOME);
    world.held = vec![];
    let mut bench = world.opened(NOTES);
    // One grant is active, and `permd` lists none.
    assert_eq!(letter(&mut bench, 'r'), Act::Nothing);
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    for _ in 0..2 {
        assert_eq!(letter(&mut bench, 'r'), Act::Nothing);
        assert_eq!(press(&mut bench, ENTER), Act::Nothing);
        press(&mut bench, DOWN);
    }
    assert_eq!(bench.focus(), Focus::Grants);

    // `permd` lists the second: from the table `R` asks for it at once.
    world.held = vec![2];
    let mut bench = world.opened(NOTES);
    assert_eq!(letter(&mut bench, 'r'), Act::Changed);
    assert_eq!(bench.confirming().map(|grant| grant.id), Some(2));
}

#[test]
fn a_confirmation_of_a_grant_that_is_gone_closes() {
    let mut world = World::walk();
    let mut bench = world.opened(NOTES);
    letter(&mut bench, 'r');
    assert_eq!(bench.focus(), Focus::Revoke);
    // Notes ended while the question stood.
    world.grants[0] = grant(1, NOTES, GRANT_RELEASED, 0, WELCOME);
    world.held.clear();
    world.of(NOTES).state = STATE_EXITED;
    world.show(&mut bench);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.focus(), Focus::Grants);
}

#[test]
fn being_covered_closes_what_was_open() {
    let world = World::walk();
    let mut bench = world.opened(NOTES);
    letter(&mut bench, 'r');
    assert_eq!(bench.focus(), Focus::Revoke);
    bench.covered();
    assert!(!bench.is_front());
    // Covered, it takes no key.
    assert_eq!(press(&mut bench, ENTER), Act::Nothing);
    bench.front(0);
    world.show(&mut bench);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.focus(), Focus::Grants);
}

// ---- System rows, End, requests --------------------------------------------

#[test]
fn a_system_row_has_no_revoke_and_no_end() {
    let mut world = World::walk();
    // Even if the kernel named a grant of a trusted service.
    world.grants.push(grant(2, DESKTOP, GRANT_ACTIVE, 0, SECOND));
    world.held.push(2);
    for pid in [INIT, PERMD, DESKTOP, BENCH] {
        let mut bench = world.opened(pid);
        assert_eq!(selected(&bench), Some(pid));
        for ch in ['r', 'k', 'c'] {
            assert_eq!(letter(&mut bench, ch), Act::Nothing);
        }
        assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));
        assert_eq!(press(&mut bench, ENTER), Act::Changed);
        for key in ['r' as u32, 'k' as u32, ENTER, SPACE] {
            assert_eq!(press(&mut bench, key), Act::Nothing);
        }
        assert_eq!(where_keys_go(&bench), (Focus::Grants, Button::None));
    }
}

#[test]
fn k_asks_with_the_focus_on_keep_and_ends_only_on_confirm() {
    let mut world = World::walk();
    let mut bench = world.opened(NOTES);
    assert_eq!(letter(&mut bench, 'k'), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::End, Button::Keep));
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));

    assert_eq!(letter(&mut bench, 'K'), Act::Changed);
    assert_eq!(press(&mut bench, LEFT), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::End, Button::Confirm));
    assert_eq!(press(&mut bench, ENTER), Act::End(NOTES));
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));

    // A process that has ended is not ended again, and a question about one
    // that ended meanwhile closes.
    letter(&mut bench, 'k');
    press(&mut bench, LEFT);
    world.of(NOTES).state = STATE_ENDED;
    world.show(&mut bench);
    assert_eq!(where_keys_go(&bench), (Focus::Table, Button::None));
    assert_eq!(letter(&mut bench, 'k'), Act::Nothing);
}

#[test]
fn a_request_cannot_be_answered() {
    let mut world = World::walk();
    world.grants.clear();
    world.held.clear();
    world.waiting.push((7, NOTES, "/docs/secret.txt"));
    let mut bench = world.opened(NOTES);
    assert_eq!(bench.selected().map(|row| row.life().word()), Some("Asks"));
    assert_eq!(bench.asks().first().map(|ask| (ask.id, ask.path())), Some((7, "/docs/secret.txt")));
    assert_eq!(bench.counts().asking, 1);

    // Nothing in the table, and nothing where the request stands.
    for key in [SPACE, 'a' as u32, 'y' as u32, 'r' as u32, RIGHT, LEFT] {
        assert_eq!(press(&mut bench, key), Act::Nothing);
    }
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.focus(), Focus::Grants);
    for key in [ENTER, SPACE, 'a' as u32, 'y' as u32, 'r' as u32, RIGHT, LEFT, UP, DOWN] {
        assert_eq!(press(&mut bench, key), Act::Nothing);
    }
    assert_eq!(where_keys_go(&bench), (Focus::Grants, Button::None));
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!(bench.focus(), Focus::Table);
}

// ---- The text copies -------------------------------------------------------

#[test]
fn nothing_is_written_while_covered_and_everything_again_on_front() {
    let mut world = World::walk();
    let mut bench = world.opened(NOTES);
    let mut copies = Copies::new("SK:WORKBENCH");
    let whole = [
        format!("{HEADER} seq=1 processes=5 grants=1 crashes=0 asking=0 debug=0"),
        format!("{VIEW} seq=1 pid=5 name=notes state=Running access=files:1 focus=table button=none"),
        format!("{GRANT} seq=1 pid=5 grant=1 state=Active revoked=0 focused=0 action=read path=/docs/welcome.txt"),
    ];
    assert_eq!(report(&mut bench, &mut copies, 1), whole);

    // The same frame under another number is no line, and what changed is
    // one.
    world.now_ms += 1000;
    world.show(&mut bench);
    assert_eq!(report(&mut bench, &mut copies, 2), [""; 0]);
    letter(&mut bench, 'r');
    assert_eq!(
        report(&mut bench, &mut copies, 3),
        [format!("{VIEW} seq=3 pid=5 name=notes state=Running access=files:1 focus=revoke button=confirm")]
    );

    // Covered: whatever happens, no line.
    bench.covered();
    world.grants[0] = grant(1, NOTES, GRANT_REVOKED, 220_000, WELCOME);
    world.held.clear();
    world.show(&mut bench);
    assert_eq!(report(&mut bench, &mut copies, 4), [""; 0]);

    // In front again: every line anew, also those that say what they said.
    bench.front(0);
    world.show(&mut bench);
    let again = [
        format!("{HEADER} seq=5 processes=5 grants=0 crashes=0 asking=0 debug=0"),
        format!("{VIEW} seq=5 pid=5 name=notes state=Running access=none focus=table button=none"),
        format!("{GRANT} seq=5 pid=5 grant=1 state=Revoked revoked=1 focused=0 action=read path=/docs/welcome.txt"),
    ];
    assert_eq!(report(&mut bench, &mut copies, 5), again);
    bench.covered();
    bench.front(0);
    world.show(&mut bench);
    assert_eq!(report(&mut bench, &mut copies, 6), again.map(|line| line.replace("seq=5", "seq=6")));
}

#[test]
fn a_request_that_waits_has_its_line_and_its_row_asks() {
    let mut world = World::walk();
    world.waiting.push((7, NOTES, "/docs/second.txt"));
    world.waiting.push((8, TICKER, "/docs/secret.txt"));
    let mut bench = world.opened(NOTES);
    let mut copies = Copies::new("SK:WORKBENCH");
    assert_eq!(
        report(&mut bench, &mut copies, 1),
        [
            format!("{HEADER} seq=1 processes=5 grants=1 crashes=0 asking=2 debug=0"),
            format!("{VIEW} seq=1 pid=5 name=notes state=Asks access=files:1 focus=table button=none"),
            format!("{GRANT} seq=1 pid=5 grant=1 state=Active revoked=0 focused=0 action=read path=/docs/welcome.txt"),
            "SK:WORKBENCH:WAITING seq=1 pid=5 request=7 action=read path=/docs/second.txt".to_string(),
        ]
    );
    // It was answered.
    world.waiting.clear();
    world.show(&mut bench);
    assert_eq!(
        report(&mut bench, &mut copies, 2),
        [
            format!("{HEADER} seq=2 processes=5 grants=1 crashes=0 asking=0 debug=0"),
            format!("{VIEW} seq=2 pid=5 name=notes state=Running access=files:1 focus=table button=none"),
        ]
    );
}

#[test]
fn the_crash_sheet_has_its_line_while_it_is_open() {
    let mut world = World::walk();
    world.of(NOTES).state = STATE_CRASHED;
    world.grants[0] = grant(1, NOTES, GRANT_RELEASED, 220_000, WELCOME);
    world.held.clear();
    world.crashes.push(crash(1, NOTES, "notes"));
    let crash_line = "SK:WORKBENCH:CRASH seq=2 pid=5 name=notes vector=14 addr=0x0 rip=0x401234 offset=0x1234";

    let mut bench = world.opened(NOTES);
    let mut copies = Copies::new("SK:WORKBENCH");
    assert_eq!(
        report(&mut bench, &mut copies, 1),
        [
            format!("{HEADER} seq=1 processes=4 grants=0 crashes=1 asking=0 debug=0"),
            format!("{VIEW} seq=1 pid=5 name=notes state=Crashed access=none focus=table button=none"),
            format!(
                "{GRANT} seq=1 pid=5 grant=1 state=Released revoked=1 focused=0 action=read path=/docs/welcome.txt"
            ),
        ]
    );
    assert_eq!(letter(&mut bench, 'c'), Act::Changed);
    assert_eq!(bench.focus(), Focus::Crash);
    assert_eq!(bench.open_crash().map(|record| record.seq), Some(1));
    assert!(!bench.registers_shown());
    assert_eq!(
        report(&mut bench, &mut copies, 2),
        [
            format!("{VIEW} seq=2 pid=5 name=notes state=Crashed access=none focus=crash button=none"),
            format!("{crash_line} registers=hidden"),
        ]
    );
    // No key but `Esc` does anything on the sheet.
    for key in ['r' as u32, 'k' as u32, ENTER, UP] {
        assert_eq!(press(&mut bench, key), Act::Nothing);
    }
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!(bench.focus(), Focus::Table);
    assert!(bench.open_crash().is_none());
    assert_eq!(
        report(&mut bench, &mut copies, 3),
        [format!("{VIEW} seq=3 pid=5 name=notes state=Crashed access=none focus=table button=none")]
    );
    // Opened again, it has its line again.
    letter(&mut bench, 'C');
    assert_eq!(
        report(&mut bench, &mut copies, 4).last(),
        Some(&format!("{crash_line} registers=hidden").replace("seq=2", "seq=4"))
    );

    // A process without a crash record has no sheet.
    let mut bench = World::walk().opened(NOTES);
    assert_eq!(letter(&mut bench, 'c'), Act::Nothing);

    // From the list of crashes, `Enter` opens the one that has the focus.
    let mut bench = world.opened(NOTES);
    press(&mut bench, TAB);
    press(&mut bench, TAB);
    assert_eq!(bench.focus(), Focus::Crashes);
    assert_eq!(letter(&mut bench, 'r'), Act::Nothing);
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.focus(), Focus::Crash);
    assert_eq!(press(&mut bench, ESC), Act::Changed);
    assert_eq!(bench.focus(), Focus::Crashes);
}

#[test]
fn registers_are_shown_only_in_debug_mode_and_never_of_a_system_process() {
    let mut world = World::walk();
    world.of(NOTES).state = STATE_CRASHED;
    world.grants[0] = grant(1, NOTES, GRANT_RELEASED, 0, WELCOME);
    world.held.clear();
    world.crashes.push(crash(1, NOTES, "notes"));
    let mut bench = Bench::new(true);
    bench.front(NOTES);
    world.show(&mut bench);
    let mut copies = Copies::new("SK:WORKBENCH");
    assert!(bench.debug());
    letter(&mut bench, 'c');
    assert!(bench.registers_shown());
    let lines = report(&mut bench, &mut copies, 1);
    assert_eq!(lines[0], format!("{HEADER} seq=1 processes=4 grants=0 crashes=1 asking=0 debug=1"));
    assert_eq!(
        lines.last().map(String::as_str),
        Some("SK:WORKBENCH:CRASH seq=1 pid=5 name=notes vector=14 addr=0x0 rip=0x401234 offset=0x1234 registers=shown")
    );

    // A record without registers, and one that is not of an image.
    world.crashes[0].flags = 0;
    world.crashes[0].image_offset = u64::MAX;
    let mut bench = Bench::new(true);
    bench.front(NOTES);
    world.show(&mut bench);
    letter(&mut bench, 'c');
    assert!(!bench.registers_shown());
    assert!(report(&mut bench, &mut copies, 2).last().is_some_and(|line| line.ends_with(" offset=- registers=hidden")));

    // The kernel keeps the registers and does not give them: the sheet's
    // text copy must not say that it shows them.
    world.crashes[0] = crash(1, NOTES, "notes");
    let mut bench = Bench::new(true);
    bench.front(NOTES);
    world.show(&mut bench);
    letter(&mut bench, 'c');
    assert!(bench.registers_shown());
    let kept = told(&mut bench, &mut copies, 3, false);
    assert!(kept.last().is_some_and(|line| line.ends_with(" offset=0x1234 registers=hidden")), "{kept:?}");

    // A trusted service that crashed: its record is read, its registers
    // never.
    let mut world = World::walk();
    world.of(PERMD).state = STATE_CRASHED;
    world.crashes.push(crash(1, PERMD, "permd"));
    let mut bench = Bench::new(true);
    bench.front(PERMD);
    world.show(&mut bench);
    assert_eq!(letter(&mut bench, 'c'), Act::Changed);
    assert!(!bench.registers_shown());
}

#[test]
fn a_workbench_made_without_the_registers_shows_them_once_it_is_allowed_to() {
    let mut world = World::walk();
    world.of(NOTES).state = STATE_CRASHED;
    world.grants[0] = grant(1, NOTES, GRANT_RELEASED, 0, WELCOME);
    world.held.clear();
    world.crashes.push(crash(1, NOTES, "notes"));
    let mut bench = Bench::new(false);
    bench.front(NOTES);
    world.show(&mut bench);
    letter(&mut bench, 'c');
    assert!(!bench.debug());
    assert!(!bench.registers_shown());
    bench.allow_registers();
    assert!(bench.debug());
    assert!(bench.registers_shown());
}

// ---- More grants than the pane has room for -------------------------------

#[test]
fn a_grant_that_is_active_is_kept_however_many_have_ended_since() {
    let mut world = World::walk();
    for id in 2..=9 {
        world.grants.push(grant(id, NOTES, GRANT_RELEASED, 0, SECOND));
    }
    let mut bench = world.opened(NOTES);
    assert_eq!(bench.grants().len(), 9);
    assert!(bench.grants().iter().any(|grant| grant.id == 1 && grant.can_revoke()));
    // `R` in the table: the one grant that can be taken back is asked about.
    assert_eq!(letter(&mut bench, 'r'), Act::Changed);
    assert_eq!(where_keys_go(&bench), (Focus::Revoke, Button::Confirm));
    assert_eq!(press(&mut bench, ENTER), Act::Revoke(1));
}

#[test]
fn the_model_has_a_place_for_every_grant_permd_lets_a_process_hold() {
    assert_eq!(GRANTS, sk_broker::admin::PER_CLIENT_MAX);
}

#[test]
fn more_records_than_places_cost_the_oldest_that_ended_and_no_active_one() {
    let mut world = World::walk();
    world.grants.clear();
    world.held.clear();
    // Seventy records, every seventh of a grant that ended. The kernel gives
    // them in the order of its places, which is not that of their numbers.
    let ended = |id: u64| id % 7 == 0;
    for id in (36..=70).chain(1..=35) {
        let state = if ended(id) { GRANT_RELEASED } else { GRANT_ACTIVE };
        world.grants.push(grant(id, NOTES, state, 0, SECOND));
        world.held.push(id);
    }
    let bench = world.opened(NOTES);
    let kept: Vec<u64> = bench.grants().iter().map(|grant| grant.id).collect();
    assert_eq!(kept.len(), GRANTS);
    // Sixty are active. Of the ten that ended, the four newest have a place.
    let wanted: Vec<u64> = (36..=70).chain(1..=35).filter(|&id| !ended(id) || [49, 56, 63, 70].contains(&id)).collect();
    assert_eq!(kept, wanted);
    assert_eq!(bench.grants().iter().filter(|grant| grant.can_revoke()).count(), 60);
}

#[test]
fn a_question_stays_with_its_grant_when_the_records_move() {
    let mut world = World::two();
    let mut bench = world.opened(NOTES);
    press(&mut bench, ENTER);
    press(&mut bench, DOWN);
    assert_eq!(press(&mut bench, ENTER), Act::Changed);
    assert_eq!(bench.confirming().map(|grant| grant.id), Some(2));
    assert_eq!(bench.grant_at(), 1);

    // A record takes a place before the two: the question is about the grant
    // it was about, and the mark is where that grant is now.
    world.grants.insert(0, grant(3, NOTES, GRANT_RELEASED, 0, SECOND));
    world.show(&mut bench);
    assert_eq!(where_keys_go(&bench), (Focus::Revoke, Button::Confirm));
    assert_eq!(bench.confirming().map(|grant| grant.id), Some(2));
    assert_eq!(bench.grant_at(), 2);
    assert_eq!(press(&mut bench, ENTER), Act::Revoke(2));
}

#[test]
fn the_grant_lines_are_those_of_the_grants_the_pane_shows() {
    let mut world = World::walk();
    for id in 2..=9 {
        world.grants.push(grant(id, NOTES, GRANT_ACTIVE, 0, SECOND));
        world.held.push(id);
    }
    let mut bench = world.opened(NOTES);
    let mut copies = Copies::new("SK:WORKBENCH");
    // The pane shows the first six of the nine.
    bench.report(1, &mut copies, true, 0..6);
    let first = lines(&mut copies);
    let ids = |lines: &[String]| -> Vec<String> {
        let grants = lines.iter().filter(|line| line.starts_with(GRANT));
        grants.map(|line| line.split(' ').find(|word| word.starts_with("grant=")).unwrap().to_string()).collect()
    };
    assert_eq!(ids(&first), ["grant=1", "grant=2", "grant=3", "grant=4", "grant=5", "grant=6"]);
    assert!(first.contains(&format!("{MORE} seq=1 pid=5 grants=3")), "{first:?}");

    // The keys go down the list, and the pane follows: the last six.
    press(&mut bench, ENTER);
    for _ in 0..8 {
        press(&mut bench, DOWN);
    }
    bench.report(2, &mut copies, true, 3..9);
    let second = lines(&mut copies);
    assert_eq!(ids(&second), ["grant=4", "grant=5", "grant=6", "grant=7", "grant=8", "grant=9"]);
    assert!(
        second.iter().any(|line| line.starts_with(GRANT) && line.contains(" grant=9 ") && line.contains("focused=1"))
    );
    // As many are not shown as before: that line is not written again.
    assert!(!second.iter().any(|line| line.starts_with(MORE)), "{second:?}");

    // No more lines than a frame has places for, whatever it is told.
    bench.report(3, &mut copies, true, 0..64);
    assert!(ids(&lines(&mut copies)).len() <= GRANT_LINES);

    // All of them fit: the line that counted the rest is not about the screen any more.
    let world = World::walk();
    world.show(&mut bench);
    bench.report(4, &mut copies, true, 0..1);
    assert!(!lines(&mut copies).iter().any(|line| line.starts_with(MORE)));
}
