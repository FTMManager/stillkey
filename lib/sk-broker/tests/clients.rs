//! `sk_broker::clients` (docs/11 section 8.12): who may ask, and how often.

use sk_broker::Path;
use sk_broker::clients::{CLIENTS_MAX, Clients, Step};
use stillkey_abi::reason;

const SECOND: u64 = 1_000_000_000;
const WELCOME: &[u8] = b"/docs/welcome.txt";

fn two() -> (Clients, usize, usize) {
    let mut clients = Clients::new();
    let a = clients.add(5, 30, 0x1004).unwrap();
    let b = clients.add(6, 31, 0x1005).unwrap();
    (clients, a, b)
}

fn asked(step: Step) -> u64 {
    match step {
        Step::Ask { request_id, .. } => request_id,
        Step::Refuse(why) => panic!("refused with reason {why}"),
    }
}

#[test]
fn a_request_is_taken_and_waits_until_it_is_decided() {
    let (mut clients, a, _) = two();
    let Step::Ask { request_id, path } = clients.request(a, 0, WELCOME) else { panic!("refused") };
    assert_eq!(request_id, 1);
    assert_eq!(path.bytes(), WELCOME);
    assert_eq!(path.below_root(), b"docs/welcome.txt");
    let waiting = clients.waiting(a).unwrap();
    assert_eq!((waiting.request_id, waiting.path.bytes(), waiting.asked_ns), (1, WELCOME, 0));
    assert_eq!(clients.by_request(1), Some(a));
    let done = clients.decided(a).unwrap();
    assert_eq!(done.request_id, 1);
    assert!(clients.waiting(a).is_none());
    assert_eq!(clients.by_request(1), None);
    assert!(clients.decided(a).is_none());
}

#[test]
fn a_second_request_while_one_waits_is_busy() {
    let (mut clients, a, _) = two();
    asked(clients.request(a, 0, WELCOME));
    assert_eq!(clients.request(a, 10, WELCOME), Step::Refuse(reason::BUSY));
    assert_eq!(clients.request(a, 5 * SECOND, b"/docs/large.bin"), Step::Refuse(reason::BUSY));
    // The one that waits is the first, unchanged.
    assert_eq!(clients.waiting(a).unwrap().path.bytes(), WELCOME);
    clients.decided(a);
    asked(clients.request(a, 5 * SECOND, b"/docs/large.bin"));
}

#[test]
fn the_ninth_request_in_a_second_is_busy() {
    let (mut clients, a, _) = two();
    for n in 0..8 {
        asked(clients.request(a, 100 + n, WELCOME));
        clients.decided(a);
    }
    assert_eq!(clients.request(a, 200, WELCOME), Step::Refuse(reason::BUSY));
    // The second is counted from the first request taken.
    assert_eq!(clients.request(a, 100 + SECOND - 1, WELCOME), Step::Refuse(reason::BUSY));
    asked(clients.request(a, 100 + SECOND, WELCOME));
    clients.decided(a);
    // And the new second has its own eight.
    for _ in 0..7 {
        asked(clients.request(a, 100 + SECOND + 5, WELCOME));
        clients.decided(a);
    }
    assert_eq!(clients.request(a, 100 + SECOND + 6, WELCOME), Step::Refuse(reason::BUSY));
}

#[test]
fn a_bad_path_is_refused_as_bad_path() {
    let long = [b'a'; 66];
    let mut longest = [b'a'; 65];
    longest[0] = b'/';
    let bad: [&[u8]; 12] = [
        b"",
        b"/",
        b"docs/welcome.txt",
        b"//docs/welcome.txt",
        b"/docs//welcome.txt",
        b"/docs/welcome.txt/",
        b"/docs/../docs/welcome.txt",
        b"/docs/./welcome.txt",
        b"/docs/wel come.txt",
        b"/docs\\welcome.txt",
        b"/docs/welcome.txt\0",
        &long,
    ];
    for path in bad {
        let (mut clients, a, _) = two();
        assert_eq!(clients.request(a, 0, path), Step::Refuse(reason::BAD_PATH), "{:?}", path);
        assert!(clients.waiting(a).is_none());
        assert!(Path::of(path).is_none());
    }
    let (mut clients, a, _) = two();
    asked(clients.request(a, 0, &longest));
}

#[test]
fn a_bad_path_is_one_of_the_eight() {
    let (mut clients, a, _) = two();
    for _ in 0..8 {
        assert_eq!(clients.request(a, 0, b"nonsense"), Step::Refuse(reason::BAD_PATH));
    }
    assert_eq!(clients.request(a, 1, WELCOME), Step::Refuse(reason::BUSY));
}

#[test]
fn request_ids_count_from_one_and_a_refusal_uses_none() {
    let (mut clients, a, b) = two();
    assert_eq!(asked(clients.request(a, 0, WELCOME)), 1);
    assert_eq!(clients.request(a, 0, WELCOME), Step::Refuse(reason::BUSY));
    assert_eq!(clients.request(b, 0, b"no slash"), Step::Refuse(reason::BAD_PATH));
    assert_eq!(asked(clients.request(b, 0, WELCOME)), 2);
    clients.decided(a);
    assert_eq!(asked(clients.request(a, 1, WELCOME)), 3);
}

#[test]
fn only_the_channel_says_which_client_is_charged() {
    let (mut clients, a, b) = two();
    // Whatever the first client sends, the second client's count and its
    // waiting request are its own. The second client's PID in the bytes
    // changes nothing: a request has no field that names a client.
    for n in 0..20u64 {
        let _ = clients.request(a, n, b"/docs/pid=6");
        clients.decided(a);
    }
    assert_eq!(clients.request(a, 30, WELCOME), Step::Refuse(reason::BUSY));
    for n in 0..8 {
        asked(clients.request(b, 30 + n, WELCOME));
        clients.decided(b);
    }
    assert_eq!(clients.request(b, 40, WELCOME), Step::Refuse(reason::BUSY));
    assert_eq!((clients.get(a).unwrap().pid, clients.get(b).unwrap().pid), (5, 6));
    assert_eq!((clients.get(a).unwrap().channel, clients.get(b).unwrap().registry_id), (0x1004, 31));
}

#[test]
fn a_client_that_is_gone_frees_its_place_and_gives_what_waited() {
    let (mut clients, a, b) = two();
    let id = asked(clients.request(a, 0, WELCOME));
    let gone = clients.gone(a).unwrap();
    assert_eq!((gone.pid, gone.channel), (5, 0x1004));
    assert_eq!(gone.waiting().unwrap().request_id, id);
    assert!(clients.get(a).is_none());
    assert!(clients.gone(a).is_none());
    assert_eq!(clients.by_request(id), None);
    // A request for a place nobody has is refused, whatever it says.
    assert_eq!(clients.request(a, 0, WELCOME), Step::Refuse(reason::BUSY));
    assert_eq!(clients.request(CLIENTS_MAX + 3, 0, WELCOME), Step::Refuse(reason::BUSY));
    // The place is used again; the other client is untouched.
    assert_eq!(clients.add(9, 30, 0x1009), Some(a));
    assert_eq!(clients.get(b).unwrap().pid, 6);
    assert_eq!(clients.iter().map(|(_, client)| client.pid).collect::<Vec<_>>(), [9, 6]);
}

#[test]
fn a_pid_is_a_client_once_and_there_are_sixty_four_places() {
    let mut clients = Clients::new();
    for pid in 0..CLIENTS_MAX as u64 {
        assert!(clients.add(pid + 2, 0, 0x1000 + pid as u32).is_some());
    }
    assert_eq!(clients.add(900, 0, 0x5000), None);
    assert_eq!(clients.add(2, 0, 0x5000), None);
    let (mut clients, _, _) = two();
    assert_eq!(clients.add(5, 30, 0x1100), None);
}

#[test]
fn the_oldest_waiting_request_has_the_lowest_id() {
    let (mut clients, a, b) = two();
    assert!(clients.oldest_waiting().is_none());
    asked(clients.request(b, 0, WELCOME));
    asked(clients.request(a, 0, b"/docs/large.bin"));
    let (slot, waiting) = clients.oldest_waiting().unwrap();
    assert_eq!((slot, waiting.request_id), (b, 1));
    clients.decided(b);
    assert_eq!(clients.oldest_waiting().unwrap().0, a);
}
