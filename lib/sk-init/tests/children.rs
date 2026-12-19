//! `init`'s table of children (docs/12 sections 8.5 and 9.1).

use sk_init::{CHILDREN_MAX, Child, Children, Role, Watch};

/// A child whose handles say which PID they belong to.
fn child(pid: u64, role: Role) -> Child {
    let process = if role == Role::Permd { 0 } else { 0x200 + pid as u32 };
    Child { pid, channel: 0x100 + pid as u32, process, role, registry_id: pid as u32 + 30, awaited: false }
}

/// The desktop's row as it stands when two apps run: `permd`, `desktop`,
/// the Workbench, Notes and Ticker, with the PIDs 2 to 6.
fn desktop_row() -> Children {
    let mut children = Children::new();
    let roles = [Role::Permd, Role::Desktop, Role::Workbench, Role::App, Role::App];
    for (pid, role) in (2..).zip(roles) {
        assert_eq!(children.add(child(pid, role)), Some(pid as usize - 2));
    }
    children
}

#[test]
fn one_wait_holds_every_child_and_the_three_things_beside_them() {
    // `permd`'s process, `modeld`'s process and the process-control channel:
    // 17 of the 32 items one wait takes (docs/13 section 9.1).
    assert_eq!(CHILDREN_MAX + 3, 17);
}

#[test]
fn a_child_takes_the_first_free_place_and_keeps_it() {
    let mut children = desktop_row();
    assert_eq!(children.get(3), Some(child(5, Role::App)));
    let listed: Vec<(usize, u64)> = children.iter().map(|(place, child)| (place, child.pid)).collect();
    assert_eq!(listed, [(0, 2), (1, 3), (2, 4), (3, 5), (4, 6)]);

    // Notes has ended. Ticker stays where it is, and the next program has
    // the place that Notes had.
    assert_eq!(children.remove(3), Some(child(5, Role::App)));
    assert_eq!(children.get(3), None);
    assert_eq!(children.get(4), Some(child(6, Role::App)));
    assert_eq!(children.add(child(7, Role::App)), Some(3));
    assert_eq!(children.add(child(8, Role::App)), Some(5));
    let listed: Vec<(usize, u64)> = children.iter().map(|(place, child)| (place, child.pid)).collect();
    assert_eq!(listed, [(0, 2), (1, 3), (2, 4), (3, 7), (4, 6), (5, 8)]);
}

#[test]
fn a_place_is_given_back_once() {
    let mut children = desktop_row();
    assert!(children.remove(3).is_some());
    assert_eq!(children.remove(3), None);
    assert_eq!(children.remove(CHILDREN_MAX), None);
    assert_eq!(children.get(CHILDREN_MAX), None);
}

#[test]
fn a_full_table_takes_no_more_until_a_child_has_ended() {
    let mut children = Children::new();
    for pid in 0..CHILDREN_MAX as u64 {
        assert!(children.has_room());
        assert_eq!(children.add(child(pid + 2, Role::App)), Some(pid as usize));
    }
    assert!(!children.has_room());
    assert_eq!(children.add(child(99, Role::App)), None);
    assert_eq!(children.iter().count(), CHILDREN_MAX);
    assert_eq!(children.end_of(99), None, "a child without a place is not listed");

    assert!(children.remove(9).is_some());
    assert!(children.has_room());
    assert_eq!(children.add(child(99, Role::App)), Some(9));
    assert!(!children.has_room());
}

#[test]
fn the_permd_that_was_started_again_has_the_place_of_the_last() {
    let mut children = desktop_row();
    assert!(children.replace(0, child(9, Role::Permd)));
    assert_eq!(children.get(0), Some(child(9, Role::Permd)));
    assert_eq!(children.iter().count(), 5);
    // A place that is free, or that there is not, is not filled this way.
    assert!(children.remove(4).is_some());
    assert!(!children.replace(4, child(10, Role::App)));
    assert!(!children.replace(CHILDREN_MAX, child(10, Role::App)));
    assert_eq!(children.get(4), None);
}

#[test]
fn a_child_is_watched_by_its_channel_and_then_by_its_process() {
    let mut children = desktop_row();
    assert_eq!(children.watch(3), Some(Watch::Channel(0x105)));
    // The channel is handed over to be closed, once.
    assert_eq!(children.hang_up(3), Some(0x105));
    assert_eq!(children.hang_up(3), None);
    assert_eq!(children.get(3).map(|child| child.channel), Some(0));
    assert_eq!(children.watch(3), Some(Watch::Process(0x205)));
    // `permd`'s process is watched apart from the table.
    assert_eq!(children.hang_up(0), Some(0x102));
    assert_eq!(children.watch(0), None);
    // A free place, and one that there is not.
    assert!(children.remove(4).is_some());
    assert_eq!((children.watch(4), children.hang_up(4)), (None, None));
    assert_eq!((children.watch(CHILDREN_MAX), children.hang_up(CHILDREN_MAX)), (None, None));
}

#[test]
fn only_an_app_that_init_started_may_be_ended() {
    let mut children = desktop_row();
    children.add(child(7, Role::Shell));
    children.add(child(8, Role::Inspector));
    assert_eq!(children.end_of(5), Some(0x205));
    assert_eq!(children.end_of(6), Some(0x206));
    // `permd`, `desktop`, the Workbench itself, a shell, an inspector.
    for system in [2, 3, 4, 7, 8] {
        assert_eq!(children.end_of(system), None, "pid {system}");
    }
    // `init`, a PID nobody has, and no PID at all.
    for unknown in [1, 99, 0, u64::MAX] {
        assert_eq!(children.end_of(unknown), None, "pid {unknown}");
    }
}

#[test]
fn an_app_that_closed_its_channel_and_lives_on_may_still_be_ended() {
    let mut children = desktop_row();
    children.hang_up(3);
    assert_eq!(children.end_of(5), Some(0x205));
}

#[test]
fn a_child_that_has_ended_is_named_by_no_pid() {
    let mut children = desktop_row();
    assert!(children.remove(3).is_some());
    assert_eq!(children.end_of(5), None, "the PID of a place that was given back");
    // The next app in that place is ended by its own PID only.
    assert_eq!(children.add(child(7, Role::App)), Some(3));
    assert_eq!(children.end_of(5), None);
    assert_eq!(children.end_of(7), Some(0x207));
}

#[test]
fn a_place_without_a_process_handle_is_never_ended() {
    // An entry that says App and holds no handle names nothing to end.
    let mut children = Children::new();
    children.add(Child { process: 0, ..child(5, Role::App) });
    assert_eq!(children.end_of(5), None);
    assert_eq!(children.watch(0), Some(Watch::Channel(0x105)));
    children.hang_up(0);
    assert_eq!(children.watch(0), None);
}
