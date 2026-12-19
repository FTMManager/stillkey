//! The numbers stage 4b adds (docs/13 section 4): a change here must be a
//! decision, not a slip.

use stillkey_abi::diag::{GrantRecord, WAIT_INPUT, WAIT_LINK};
use stillkey_abi::launcher::{self, REGISTRY};
use stillkey_abi::msg::*;
use stillkey_abi::*;

#[test]
fn the_version_the_two_calls_and_the_link() {
    assert_eq!(ABI_VERSION, 5);
    assert_eq!((SYS_LINK_READ, SYS_LINK_WRITE), (29, 30));
    assert_eq!((object::INPUT, object::LINK), (10, 11));
    assert_eq!((LINK_PORT, LINK_IRQ, LINK_VECTOR), (0x2F8, 3, 0x23));
    assert_eq!((LINK_RING, LINK_WRITE_MAX), (4096, 256));
    assert_eq!((WAIT_INPUT, WAIT_LINK), (5, 6));
    assert_eq!((WAIT_MANY_MAX, MODELD_RESTARTS_MAX), (32, 5));
}

#[test]
fn the_master_mask_opens_one_line_for_each_device_that_answered() {
    assert_eq!(pic_master_mask(false, false), 0xEE);
    assert_eq!(pic_master_mask(true, false), 0xEC);
    assert_eq!(pic_master_mask(false, true), 0xE6);
    assert_eq!(pic_master_mask(true, true), 0xE4);
    assert_eq!(
        (PIC_MASTER_MASK, PIC_MASTER_MASK_KEYBOARD),
        (pic_master_mask(false, false), pic_master_mask(true, false))
    );
    // The timer and the console are open in each; the link is line 3.
    for (keyboard, link) in [(false, false), (true, false), (false, true), (true, true)] {
        let mask = pic_master_mask(keyboard, link);
        assert_eq!(mask & 1, 0);
        assert_eq!(mask & (1 << CONSOLE_IRQ), 0);
        assert_eq!(mask & (1 << INPUT_IRQ) == 0, keyboard);
        assert_eq!(mask & (1 << LINK_IRQ) == 0, link);
        assert_eq!(mask & 0xE4, 0xE4, "a line with no device is open");
    }
}

#[test]
fn the_new_actions_actors_and_reasons_have_their_codes_and_words() {
    let actions = [
        (action::READ, 1, "read"),
        (action::START, 2, "start"),
        (action::SEE, 3, "see"),
        (action::TYPE, 4, "type"),
        (action::END, 5, "end"),
    ];
    for (code, want, word) in actions {
        assert_eq!(code, want);
        assert_eq!(action::name(code), Some(word));
        assert_eq!(action::of_name(word.as_bytes()), Some(code));
    }
    assert_eq!((action::name(0), action::name(6), action::name(0x10)), (None, None, None));
    assert_eq!((action::of_name(b""), action::of_name(b"Read"), action::of_name(b"types")), (None, None, None));
    // `read` is over a file, the four new ones over an app.
    assert_eq!([0, 1, 2, 3, 4, 5, 6, 0x10].map(action::over_app), [false, false, true, true, true, true, false, false]);

    assert_eq!((actor::DESKTOP, actor::name(7)), (7, Some("desktop")));
    assert_eq!((actor::ASSISTANT, actor::name(8)), (8, Some("assistant")));
    assert_eq!((actor::name(9), actor::name(15)), (None, None));
    assert!(!actor::is_policy(actor::DESKTOP) && !actor::is_policy(actor::ASSISTANT));

    assert_eq!((reason::HANDS_OFF, reason::name(7)), (7, Some("hands-off")));
    assert_eq!((reason::NOT_DELEGABLE, reason::name(8)), (8, Some("not-delegable")));
    assert_eq!(reason::name(9), None);
}

#[test]
fn the_names_a_process_is_ended_in_and_a_grant_is_revoked_in() {
    // Call 17 gains the assistant; a person at the prompt ends nothing.
    let ends: Vec<u32> = (0..=20).filter(|&code| actor::ends(code)).collect();
    assert_eq!(ends, [actor::SHELL, actor::WORKBENCH, actor::INIT, actor::ASSISTANT]);
    // Call 19 gains the desktop, and keeps the test policies.
    let revokes: Vec<u32> = (0..=20).filter(|&code| actor::revokes(code)).collect();
    assert_eq!(revokes, [actor::PROMPT, actor::SHELL, actor::WORKBENCH, actor::DESKTOP, 16, 17, 18, 19]);
    // Only the desktop's revocation says why: it is the person's hands-off.
    for code in 0..=20 {
        let why = if code == actor::DESKTOP { reason::HANDS_OFF } else { reason::NONE };
        assert_eq!(actor::revoke_reason(code), why, "{code}");
    }
}

#[test]
fn the_what_of_a_grant_over_an_app_holds_the_action_and_the_image_entry() {
    assert_eq!(action::what(action::TYPE, 9), 4 | 9 << 32);
    assert_eq!(action::of_what(4 | 9 << 32), Some((action::TYPE, 9)));
    for code in [action::START, action::SEE, action::TYPE, action::END] {
        for entry in [0, 3, u32::MAX] {
            assert_eq!(action::of_what(action::what(code, entry)), Some((code, entry)));
        }
    }
    // `read` is over a file, and the others are no action: none of them is a `what`.
    for code in [0, action::READ, 6, 0x10, 0xFF] {
        assert_eq!(action::of_what(u64::from(code) | 3 << 32), None, "{code}");
    }
    // The bits between the action and the entry say nothing, and must be clear.
    for bit in 8..32 {
        assert_eq!(action::of_what(action::what(action::TYPE, 3) | 1 << bit), None, "bit {bit}");
    }
    // The 0 of a file's grant is no `what` either.
    assert_eq!(action::of_what(0), None);
}

#[test]
fn the_scenarios_the_launch_flag_and_the_test_event_of_stage_4b() {
    let scenarios = [
        SCENARIO_M4_ASSIST,
        SCENARIO_M4_ASSIST_HOSTILE,
        SCENARIO_M4_ASSIST_NOLINK,
        SCENARIO_M4_LINK,
        SCENARIO_M4_CHGRANT,
    ];
    assert_eq!(scenarios, [24, 25, 26, 27, 28]);
    assert_eq!((LAUNCH_PROBE, LAUNCH_MODEL), (32, 64));
    assert_eq!((EVENT_FLOOD_IN_PLACE, EVENT_KILL_MODELD), (3, 4));
}

#[test]
fn the_registry_has_the_assistant_and_the_probe_and_says_who_is_outside() {
    assert_eq!((launcher::ASSISTANT, launcher::ASSIST_PROBE), (5, 6));
    let assistant = launcher::row(5).unwrap();
    assert_eq!((assistant.image, assistant.process, assistant.name), ("bin/assistant", "assistant", "Assistant"));
    assert_eq!(assistant.about, "Asks for what the model wants to do");
    assert!(assistant.listed && !assistant.system && assistant.outside);
    let probe = launcher::row(6).unwrap();
    assert_eq!((probe.image, probe.process, probe.name), ("bin/assist-probe", "assist-probe", "Assist probe"));
    assert_eq!(probe.about, "Tries what a delegate must not reach");
    assert!(!probe.listed && !probe.system && probe.outside);
    let outside: Vec<bool> = REGISTRY.iter().map(|row| row.outside).collect();
    assert_eq!(outside, [false, false, false, false, false, true, true]);
    assert_eq!(launcher::row(7), None);
}

#[test]
fn an_app_can_be_delegated_when_it_is_listed_of_class_app_and_not_outside() {
    // Notes, Ticker and Faulter; not the Workbench (System), the imposter
    // (not listed), the Assistant or the probe (Outside), or no row at all.
    let delegable: Vec<bool> = (0..8).map(launcher::delegable).collect();
    assert_eq!(delegable, [true, true, true, false, false, false, false, false]);
    assert!(!launcher::delegable(u32::MAX));
    // What the desktop may ask `init` to start gains the Assistant alone.
    let startable: Vec<bool> = (0..8).map(launcher::startable).collect();
    assert_eq!(startable, [true, true, true, false, false, true, false, false]);
    // A target is named by its process: the row of a name, and only of a whole name.
    assert_eq!(launcher::row_of_process(b"notes"), Some(launcher::NOTES));
    assert_eq!(launcher::row_of_process(b"assist-probe"), Some(launcher::ASSIST_PROBE));
    for name in
        [&b""[..], b"note", b"notes ", b"Notes", b"bin/notes", b"desktop", b"permd", b"init", b"modeld", b"launcher"]
    {
        assert_eq!(launcher::row_of_process(name), None, "{name:?}");
    }
}

#[test]
fn the_words_of_a_model_turn_have_their_codes() {
    use stillkey_abi::assist::*;
    // What is new in a turn, and what a reply is: a text, `ask`, or an action.
    assert_eq!((ROLE_USER, ROLE_RESULT), (1, 2));
    assert_eq!([0, 1, 2, 3].map(role_name), [None, Some("user"), Some("result"), None]);
    assert_eq!((TOOL_TEXT, TOOL_ASK), (0, 0x10));
    assert!(action::name(TOOL_TEXT).is_none() && action::name(TOOL_ASK).is_none(), "no action has these codes");
    // Why there is no answer.
    assert_eq!((NO_MODEL_DOWN, NO_MODEL_TIMEOUT, NO_MODEL_REFUSED, NO_MODEL_BUSY), (1, 2, 3, 4));
    let whys = [0, 1, 2, 3, 4, 5].map(no_model_name);
    assert_eq!(whys, [None, Some("down"), Some("timeout"), Some("refused"), Some("busy"), None]);
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[test]
fn a_grant_record_says_what_was_done_how_often_and_to_which_image() {
    assert_eq!(GrantRecord::SIZE, 192);
    let mut label = [0u8; 112];
    label[..14].copy_from_slice(b"type app:notes");
    let record = GrantRecord {
        id: 12,
        grantee_pid: 7,
        creator_pid: 2,
        created_ms: 100,
        ended_ms: 0,
        revoked_ms: 0,
        state: 1,
        rights: 3,
        actor: 1,
        handles: 1,
        uses: 0x0102_0304_0506,
        action: action::TYPE,
        target: 9,
        label,
    };
    let bytes = record.encode();
    assert_eq!(bytes.len(), 192);
    // What stage 4a had stays where it was.
    assert_eq!([0, 8, 16, 24, 32, 40].map(|at| u64_at(&bytes, at)), [12, 7, 2, 100, 0, 0]);
    assert_eq!([48, 52, 56, 60].map(|at| u32_at(&bytes, at)), [1, 3, 1, 1]);
    // The three new fields stand before the label.
    assert_eq!(u64_at(&bytes, 64), 0x0102_0304_0506);
    assert_eq!((u32_at(&bytes, 72), u32_at(&bytes, 76)), (4, 9));
    assert_eq!(&bytes[80..94], b"type app:notes");
    assert!(bytes[94..].iter().all(|&b| b == 0));
    assert_eq!(GrantRecord::decode(&bytes), Some(record));
    assert_eq!(GrantRecord::decode(&bytes[..191]), None);
}
