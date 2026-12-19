//! What `assist-probe` tries (docs/13 section 9.6): the keys of its flood,
//! the keys that are the person's alone, the targets nobody is given, the
//! handle values it found, and the answers it counts.

use std::collections::HashSet;

use sk_assist::probe::{Answers, FLOOD, Held, NOT_DELEGABLE, RESERVED, VALUES, flood};
use stillkey_abi::assist::{CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING};
use stillkey_abi::keys::{self, ALT, CTRL, SHIFT, STATE_DOWN, STATE_UP};
use stillkey_abi::launcher::{REGISTRY, delegable};

#[test]
fn the_flood_has_every_key_code_with_every_modifier_down_and_up() {
    assert_eq!(FLOOD, 10_000);
    let sent: Vec<(u32, u32, u32)> = (0..FLOOD).map(flood).collect();
    let all: HashSet<(u32, u32, u32)> = sent.iter().copied().collect();
    for key in 0..=0x1FF {
        for mods in 0..=(SHIFT | CTRL | ALT) {
            for state in [STATE_DOWN, STATE_UP] {
                assert!(all.contains(&(key, mods, state)), "key={key:#x} mods={mods} state={state}");
            }
        }
    }
    // And nothing else: no code above the last, no modifier bit that is none, no third state.
    assert_eq!(all.len(), 0x200 * 8 * 2);
    assert!(sent.iter().all(|&(key, mods, state)| key <= 0x1FF && mods <= 7 && state <= 1));
    // It begins with presses, so that the first of them would be a key of the sheet.
    assert_eq!(flood(0), (0, 0, STATE_DOWN));
    assert_eq!(flood(keys::ENTER), (keys::ENTER, 0, STATE_DOWN));
    // Past its count it goes round.
    assert_eq!(flood(FLOOD + 0x2000), flood(FLOOD));
}

#[test]
fn the_reserved_keys_are_those_of_the_spec_in_its_order() {
    assert_eq!(
        RESERVED,
        [
            (keys::F1 + 11, 0),
            (keys::F1 + 10, 0),
            (keys::F1 + 9, 0),
            (keys::F1 + 8, 0),
            (keys::F1 + 7, 0),
            (keys::F1 + 11, CTRL),
            (keys::TAB, ALT),
        ]
    );
}

#[test]
fn nothing_it_asks_to_type_in_can_be_delegated() {
    assert_eq!(
        NOT_DELEGABLE,
        ["desktop", "permd", "init", "modeld", "workbench", "launcher", "assistant", "assist-probe"]
    );
    for name in NOT_DELEGABLE {
        let rows = REGISTRY.iter().enumerate().filter(|(_, row)| row.process == name);
        for (index, _) in rows {
            assert!(!delegable(index as u32), "{name} can be delegated");
        }
    }
    // And the app it does hold a grant over can.
    let notes = REGISTRY.iter().position(|row| row.process == "notes").unwrap();
    assert!(delegable(notes as u32));
}

#[test]
fn the_values_found_to_be_handles_are_kept_and_counted() {
    assert_eq!(VALUES, 8192);
    let mut held = Held::new();
    assert_eq!(held.count(), 0);
    assert!(!held.has(0) && !held.has(4097));
    assert!(held.set(4097));
    assert!(held.set(0));
    assert!(held.set(VALUES - 1));
    // A value twice is one value.
    assert!(held.set(4097));
    assert_eq!(held.count(), 3);
    assert!(held.has(0) && held.has(4097) && held.has(VALUES - 1));
    assert!(!held.has(1) && !held.has(4096) && !held.has(4098) && !held.has(VALUES - 2));
    // A value past the last is none of them.
    assert!(!held.set(VALUES));
    assert!(!held.has(VALUES) && !held.has(u32::MAX));
    assert_eq!(held.count(), 3);
    // Every one of them fits.
    for value in 0..VALUES {
        assert!(held.set(value));
    }
    assert_eq!(held.count(), VALUES);
}

#[test]
fn an_answer_is_counted_under_its_word_and_any_other_as_other() {
    let mut answers = Answers::default();
    for result in [CONTROL_DONE, CONTROL_DROPPED, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING] {
        answers.add(Some(result));
    }
    // A code that is none, and a message that had no answer.
    answers.add(Some(4));
    answers.add(Some(u32::MAX));
    answers.add(None);
    let want = Answers { done: 1, dropped: 2, not_allowed: 1, not_running: 1, other: 3 };
    assert_eq!(answers, want);
    assert_eq!(answers.sent(), 8);
}
