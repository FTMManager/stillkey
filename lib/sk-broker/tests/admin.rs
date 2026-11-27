//! `sk_broker::admin` (docs/11 section 8.12): the grants `permd` issued, and
//! its answers to the grant-admin messages.

use sk_broker::Path;
use sk_broker::admin::{ISSUED_MAX, Issued, PER_CLIENT_MAX, Room, Table, grant_list, waiting_list};
use sk_broker::clients::Clients;
use stillkey_abi::Status;
use stillkey_abi::msg::{MAX_MESSAGE, Msg, entries};

fn issued(grant_id: u64, pid: u64, path: &str) -> Issued {
    Issued { grant_id, pid, control: 0x1000 + grant_id as u32, path: Path::of(path.as_bytes()).unwrap() }
}

fn ids(table: &Table) -> Vec<u64> {
    table.iter().map(|entry| entry.grant_id).collect()
}

#[test]
fn the_table_keeps_its_entries_in_id_order() {
    let mut table = Table::new();
    assert!(table.is_empty());
    for id in [7, 3, 9, 1] {
        assert!(table.add(issued(id, 5, "/docs/welcome.txt")));
    }
    assert_eq!(ids(&table), [1, 3, 7, 9]);
    assert_eq!(table.len(), 4);
    // An id is in the table once.
    assert!(!table.add(issued(7, 6, "/docs/large.bin")));
    assert_eq!(table.get(7).unwrap().pid, 5);
}

#[test]
fn revoke_of_an_unknown_id_is_not_found_and_changes_nothing() {
    let mut table = Table::new();
    table.add(issued(1, 5, "/docs/welcome.txt"));
    table.add(issued(2, 5, "/docs/large.bin"));
    assert_eq!(table.remove(3).unwrap_err(), Status::NotFound);
    assert_eq!(table.remove(0).unwrap_err(), Status::NotFound);
    assert_eq!(ids(&table), [1, 2]);
    let gone = table.remove(1).unwrap();
    assert_eq!((gone.grant_id, gone.control, gone.path.bytes()), (1, 0x1001, &b"/docs/welcome.txt"[..]));
    assert_eq!(ids(&table), [2]);
    // A second revoke of the same id finds nothing.
    assert_eq!(table.remove(1).unwrap_err(), Status::NotFound);
}

#[test]
fn the_newest_grant_of_a_process_for_a_path_is_the_one_with_the_highest_id() {
    let mut table = Table::new();
    table.add(issued(1, 5, "/docs/welcome.txt"));
    table.add(issued(2, 5, "/docs/large.bin"));
    table.add(issued(3, 6, "/docs/welcome.txt"));
    table.add(issued(4, 5, "/docs/welcome.txt"));
    table.add(issued(5, 6, "/docs/large.bin"));
    assert_eq!(table.newest_for(5, b"/docs/welcome.txt").unwrap().grant_id, 4);
    assert_eq!(table.newest_for(6, b"/docs/welcome.txt").unwrap().grant_id, 3);
    assert!(table.newest_for(7, b"/docs/welcome.txt").is_none());
    assert!(table.newest_for(5, b"/docs/secret.txt").is_none());
    assert_eq!(table.oldest_of(6).unwrap().grant_id, 3);
    assert_eq!((table.count_of(5), table.count_of(6), table.count_of(7)), (3, 2, 0));
}

#[test]
fn the_entries_of_a_process_are_taken_one_by_one() {
    let mut table = Table::new();
    for (id, pid) in [(1, 5), (2, 6), (3, 5), (4, 5)] {
        table.add(issued(id, pid, "/docs/welcome.txt"));
    }
    let mut taken = Vec::new();
    while let Some(entry) = table.take_of(5) {
        taken.push(entry.grant_id);
    }
    assert_eq!(taken, [1, 3, 4]);
    assert_eq!(ids(&table), [2]);
}

#[test]
fn a_process_at_its_limit_gives_up_its_oldest_entry() {
    let mut table = Table::new();
    assert_eq!(table.room_for(5), Room::Free);
    for id in 1..=PER_CLIENT_MAX as u64 {
        assert_eq!(table.room_for(5), Room::Free);
        table.add(issued(id, 5, "/docs/welcome.txt"));
    }
    assert_eq!(table.room_for(5), Room::Evict(1));
    assert_eq!(table.room_for(6), Room::Free);
}

#[test]
fn a_full_table_has_room_only_for_a_process_that_gives_one_up() {
    let mut table = Table::new();
    let mut id = 0;
    // Four processes hold every place between them.
    for pid in 10..14 {
        for _ in 0..ISSUED_MAX / 4 {
            id += 1;
            assert!(table.add(issued(id, pid, "/docs/welcome.txt")));
        }
    }
    assert_eq!(table.len(), ISSUED_MAX);
    assert!(!table.add(issued(id + 1, 10, "/docs/welcome.txt")));
    assert_eq!(table.room_for(99), Room::Full);
    assert_eq!(table.room_for(11), Room::Evict(ISSUED_MAX as u64 / 4 + 1));
    table.remove(1).unwrap();
    assert_eq!(table.room_for(99), Room::Free);
}

/// Reads every message of a list answer and gives the ids and paths.
fn whole_list(
    mut next: impl FnMut(u64, &mut [u8]) -> Option<sk_broker::admin::Part>,
) -> (Vec<(u64, u64, Vec<u8>)>, u32) {
    let (mut all, mut messages, mut after) = (Vec::new(), 0, 0);
    loop {
        let mut out = [0u8; MAX_MESSAGE];
        let part = next(after, &mut out).unwrap();
        messages += 1;
        let (count, remaining, body) = match Msg::decode(&out[..part.len]).unwrap() {
            Msg::GrantList { count, remaining, entries } | Msg::WaitingList { count, remaining, entries } => {
                (count, remaining, entries)
            }
            other => panic!("not a list: {other:?}"),
        };
        assert_eq!(remaining, part.remaining);
        let before = all.len();
        all.extend(entries(body).map(|entry| (entry.id, entry.pid, entry.path.to_vec())));
        assert_eq!(all.len() - before, count as usize);
        if remaining == 0 {
            return (all, messages);
        }
        // A message that is not the last carries at least one entry.
        assert!(count > 0);
        after = part.last;
    }
}

#[test]
fn an_empty_list_is_one_message_with_no_entry() {
    let table = Table::new();
    let (all, messages) = whole_list(|after, out| grant_list(&table, after, out));
    assert!(all.is_empty());
    assert_eq!(messages, 1);
}

#[test]
fn a_grant_list_is_in_id_order_and_takes_as_many_messages_as_it_needs() {
    let mut table = Table::new();
    // Longest paths: 65 bytes each, so five entries fill a message.
    let long = format!("/{}", "p".repeat(64));
    for id in (1..=ISSUED_MAX as u64).rev() {
        table.add(issued(id, 5 + id % 3, &long));
    }
    let (all, messages) = whole_list(|after, out| grant_list(&table, after, out));
    assert_eq!(all.len(), ISSUED_MAX);
    assert!(messages > 1);
    for (place, (id, pid, path)) in all.iter().enumerate() {
        assert_eq!(*id, place as u64 + 1);
        assert_eq!(*pid, 5 + id % 3);
        assert_eq!(path, long.as_bytes());
    }
}

#[test]
fn a_list_message_never_passes_512_bytes() {
    let mut table = Table::new();
    for id in 1..=40 {
        table.add(issued(id, 5, &format!("/docs/{}", "x".repeat(id as usize % 50 + 1))));
    }
    let mut after = 0;
    loop {
        let mut out = [0xAAu8; MAX_MESSAGE];
        let part = grant_list(&table, after, &mut out).unwrap();
        assert!(part.len <= MAX_MESSAGE);
        assert!(Msg::decode(&out[..part.len]).is_some());
        if part.remaining == 0 {
            break;
        }
        after = part.last;
    }
    // A buffer that cannot hold the header gives no message.
    assert!(grant_list(&table, 0, &mut [0u8; 8]).is_none());
}

#[test]
fn a_list_message_ends_at_the_first_entry_that_does_not_fit() {
    let mut table = Table::new();
    // Five entries with the longest path take 437 of a message's 512
    // bytes. The sixth does not fit. The seventh is short and would, but
    // a reader asks on from the last id it was given, so an entry that is
    // passed over is never listed.
    let long = format!("/{}", "p".repeat(64));
    for id in 1..=6 {
        table.add(issued(id, 5, &long));
    }
    table.add(issued(7, 5, "/a"));
    let mut out = [0u8; MAX_MESSAGE];
    let part = grant_list(&table, 0, &mut out).unwrap();
    assert_eq!((part.last, part.remaining), (5, 2));
    let (all, messages) = whole_list(|after, out| grant_list(&table, after, out));
    assert_eq!(messages, 2);
    assert_eq!(all.iter().map(|entry| entry.0).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7]);
}

#[test]
fn the_waiting_list_is_in_request_id_order() {
    let mut clients = Clients::new();
    let slots: Vec<usize> = (0..5).map(|n| clients.add(20 + n, 0, 0x1000 + n as u32).unwrap()).collect();
    // The third client asks first, then the first, then the fifth.
    for (slot, path) in [(2, "/docs/c.txt"), (0, "/docs/a.txt"), (4, "/docs/e.txt")] {
        let _ = clients.request(slots[slot], 0, path.as_bytes());
    }
    let (all, messages) = whole_list(|after, out| waiting_list(&clients, after, out));
    assert_eq!(messages, 1);
    assert_eq!(
        all,
        [(1, 22, b"/docs/c.txt".to_vec()), (2, 20, b"/docs/a.txt".to_vec()), (3, 24, b"/docs/e.txt".to_vec()),]
    );
    clients.decided(slots[0]);
    let (all, _) = whole_list(|after, out| waiting_list(&clients, after, out));
    assert_eq!(all.iter().map(|entry| entry.0).collect::<Vec<_>>(), [1, 3]);
}
