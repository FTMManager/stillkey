//! What `init` knows of `modeld` and of the programs that talk to it
//! (docs/13 section 9.1, D-A-10).
//!
//! The API these tests ask for:
//!
//!   Role::Outside                 an app whose row declares Outside
//!   Role::Modeld                  the program that holds the link
//!   Role::app(outside) -> Role    (const) the role of an app of the registry
//!   Role::is_app(self) -> bool    App and Outside
//!   Role::model(self) -> bool     whether the program is given a model channel while `modeld` runs
//!   Children::room() -> usize     the free places
//!   Children::outside()           the Outside programs `init` still listens to, in the order of the places
//!   Modeld::new(restarts_max)     (const)
//!   Modeld::wanted(), runs(), lost(), restarts()
//!   Modeld::started()             one was started
//!   Modeld::ended() -> After      the one that ran has ended
//!   After::Again                  a new one may be started
//!   After::Lost(restarts)         `init` has given up

use sk_init::{After, CHILDREN_MAX, Child, Children, Modeld, Role};

const ROLES: [Role; 8] =
    [Role::App, Role::Outside, Role::Inspector, Role::Permd, Role::Shell, Role::Desktop, Role::Workbench, Role::Modeld];

/// A child whose handles say which PID they belong to. The processes of
/// `permd` and of `modeld` are kept apart from the table.
fn child(pid: u64, role: Role) -> Child {
    let process = if matches!(role, Role::Permd | Role::Modeld) { 0 } else { 0x200 + pid as u32 };
    Child { pid, channel: 0x100 + pid as u32, process, role, registry_id: pid as u32 + 30, awaited: false }
}

/// The desktop's row in `m4-assist-hostile` (docs/13 section 10): `permd`,
/// `desktop`, the Workbench, `modeld`, `assist-probe`, Ticker, Notes and the
/// Assistant, with the PIDs 2 to 9.
fn hostile_row() -> Children {
    let mut children = Children::new();
    let roles =
        [Role::Permd, Role::Desktop, Role::Workbench, Role::Modeld, Role::Outside, Role::App, Role::App, Role::Outside];
    for (pid, role) in (2..).zip(roles) {
        assert_eq!(children.add(child(pid, role)), Some(pid as usize - 2));
    }
    children
}

// ---- The roles ---------------------------------------------------------------

#[test]
fn an_app_of_the_registry_is_outside_when_its_row_says_so() {
    assert_eq!((Role::app(false), Role::app(true)), (Role::App, Role::Outside));
}

#[test]
fn an_outside_program_is_an_app_and_nothing_else_is() {
    for role in ROLES {
        assert_eq!(role.is_app(), matches!(role, Role::App | Role::Outside), "{role:?}");
    }
}

#[test]
fn only_a_program_declared_outside_is_given_a_model_channel() {
    // Criterion 34: Notes, `permd`, `desktop` and the Workbench never get one,
    // and `modeld` serves the channels and holds none of its own.
    for role in ROLES {
        assert_eq!(role.model(), role == Role::Outside, "{role:?}");
    }
}

// ---- The table ---------------------------------------------------------------

#[test]
fn the_free_places_are_counted() {
    // An Outside program that `modeld` is started for needs two.
    let mut children = Children::new();
    assert_eq!(children.room(), CHILDREN_MAX);
    for pid in 0..CHILDREN_MAX as u64 {
        assert_eq!((children.room(), children.has_room()), (CHILDREN_MAX - pid as usize, true));
        children.add(child(pid + 2, Role::App));
    }
    assert_eq!((children.room(), children.has_room()), (0, false));
    children.remove(3);
    children.remove(9);
    assert_eq!((children.room(), children.has_room()), (2, true));
}

#[test]
fn the_outside_programs_that_run_are_listed_in_the_order_of_their_places() {
    let mut children = hostile_row();
    let pids = |children: &Children| children.outside().map(|child| child.pid).collect::<Vec<u64>>();
    assert_eq!(pids(&children), [6, 9]);
    assert!(children.outside().all(|child| child.role == Role::Outside && child.channel != 0));

    // One that closed its channel cannot be sent a new one: it is not listed.
    assert_eq!(children.hang_up(4), Some(0x106));
    assert_eq!(pids(&children), [9]);
    // One that has ended, and the next program in its place.
    assert!(children.remove(7).is_some());
    assert_eq!(pids(&children), []);
    assert_eq!(children.add(child(10, Role::Outside)), Some(7));
    assert_eq!(pids(&children), [10]);
    // No app that is not Outside, whatever else the table holds.
    assert_eq!(Children::new().outside().count(), 0);
}

#[test]
fn an_outside_program_may_be_ended_and_modeld_may_not() {
    let children = hostile_row();
    // The probe, Ticker, Notes and the Assistant.
    for app in [6, 7, 8, 9] {
        assert_eq!(children.end_of(app), Some(0x200 + app as u32), "pid {app}");
    }
    // `permd`, `desktop`, the Workbench and `modeld`.
    for system in [2, 3, 4, 5] {
        assert_eq!(children.end_of(system), None, "pid {system}");
    }
    // A program in the role of `modeld` that kept its process handle in the
    // table is no app for that.
    let mut children = Children::new();
    children.add(Child { process: 0x205, ..child(5, Role::Modeld) });
    assert_eq!(children.end_of(5), None);
}

// ---- `modeld` ------------------------------------------------------------------

#[test]
fn modeld_is_wanted_until_one_runs() {
    let mut modeld = Modeld::new(5);
    // No Outside program was started yet: none runs, and none is given up.
    assert_eq!((modeld.wanted(), modeld.runs(), modeld.lost(), modeld.restarts()), (true, false, false, 0));
    // A start that failed is not told, and leaves it wanted.
    assert!(modeld.wanted());
    modeld.started();
    assert_eq!((modeld.wanted(), modeld.runs(), modeld.lost(), modeld.restarts()), (false, true, false, 0));
}

#[test]
fn it_is_started_again_five_times_and_given_up_at_its_sixth_end() {
    let mut modeld = Modeld::new(5);
    modeld.started();
    for restart in 1..=5 {
        assert_eq!(modeld.ended(), After::Again, "end {restart}");
        assert_eq!((modeld.wanted(), modeld.runs(), modeld.lost()), (true, false, false));
        // The count is of the starts, not of the ends.
        assert_eq!(modeld.restarts(), restart - 1);
        modeld.started();
        assert_eq!((modeld.runs(), modeld.restarts()), (true, restart));
    }
    assert_eq!(modeld.ended(), After::Lost(5));
    assert_eq!((modeld.wanted(), modeld.runs(), modeld.lost(), modeld.restarts()), (false, false, true, 5));
}

#[test]
fn what_was_given_up_stays_given_up() {
    let mut modeld = Modeld::new(5);
    modeld.started();
    for _ in 0..5 {
        modeld.ended();
        modeld.started();
    }
    assert_eq!(modeld.ended(), After::Lost(5));
    // Neither an end nor a start that comes all the same brings it back.
    assert_eq!(modeld.ended(), After::Lost(5));
    modeld.started();
    assert_eq!((modeld.wanted(), modeld.runs(), modeld.lost(), modeld.restarts()), (false, false, true, 5));
}

#[test]
fn a_modeld_that_waits_for_the_next_outside_program_counts_like_one_started_at_once() {
    // No Outside program ran when it ended (D-A-10): `init` starts none, and
    // the next start of an Outside program finds it wanted.
    let mut modeld = Modeld::new(5);
    modeld.started();
    assert_eq!(modeld.ended(), After::Again);
    assert_eq!((modeld.wanted(), modeld.restarts()), (true, 0));
    // A start that fails in between changes nothing.
    assert_eq!((modeld.wanted(), modeld.restarts()), (true, 0));
    modeld.started();
    assert_eq!(modeld.restarts(), 1);
    for _ in 0..4 {
        assert_eq!(modeld.ended(), After::Again);
        modeld.started();
    }
    assert_eq!(modeld.ended(), After::Lost(5));
}

#[test]
fn an_end_while_none_runs_counts_nothing() {
    let mut modeld = Modeld::new(5);
    assert_eq!(modeld.ended(), After::Again);
    assert_eq!((modeld.wanted(), modeld.runs(), modeld.restarts()), (true, false, 0));
    modeld.started();
    assert_eq!(modeld.ended(), After::Again);
    // The same end, told twice.
    assert_eq!(modeld.ended(), After::Again);
    modeld.started();
    assert_eq!(modeld.restarts(), 1);
}

#[test]
fn the_limit_is_the_one_it_was_made_with() {
    // With no restart allowed the first end is the last.
    let mut modeld = Modeld::new(0);
    modeld.started();
    assert_eq!(modeld.ended(), After::Lost(0));
    assert!(modeld.lost() && !modeld.wanted());

    let mut modeld = Modeld::new(2);
    modeld.started();
    assert_eq!(modeld.ended(), After::Again);
    modeld.started();
    assert_eq!(modeld.ended(), After::Again);
    modeld.started();
    assert_eq!(modeld.ended(), After::Lost(2));
}
