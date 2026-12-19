//! The numbers are an interface: a change here must be a decision, not a slip.

use stillkey_abi::*;

#[test]
fn call_numbers_are_0_to_9_in_the_documented_order() {
    let calls = [
        SYS_ABI_VERSION,
        SYS_DEBUG_WRITE,
        SYS_EXIT,
        SYS_YIELD,
        SYS_SLEEP,
        SYS_CLOCK,
        SYS_MEM_ALLOC,
        SYS_MEM_FREE,
        SYS_HANDLE_CLOSE,
        SYS_DIAG_READ,
    ];
    for (want, got) in calls.iter().enumerate() {
        assert_eq!(*got, want as u64);
    }
}

#[test]
fn milestone_3_calls_and_version() {
    assert_eq!(ABI_VERSION, 5);
    let calls = [
        (SYS_HANDLE_DUPLICATE, 10),
        (SYS_CHANNEL_CREATE, 11),
        (SYS_CHANNEL_WRITE, 12),
        (SYS_CHANNEL_READ, 13),
        (SYS_WAIT, 14),
        (SYS_DIR_OPEN, 15),
        (SYS_FILE_READ, 16),
        (SYS_FILE_STAT, 17),
        (SYS_GRANT_CREATE, 18),
        (SYS_GRANT_REVOKE, 19),
        (SYS_PROCESS_SPAWN, 20),
        (SYS_PROCESS_KILL, 21),
        (SYS_DIAG_NOTE, 22),
        (SYS_WAIT_MANY, 26),
        (SYS_CONSOLE_READ, 27),
    ];
    for (got, want) in calls {
        assert_eq!(got, want);
    }
}

#[test]
fn status_codes_and_names() {
    let want = [
        (0, "OK"),
        (1, "BAD_HANDLE"),
        (2, "WRONG_TYPE"),
        (3, "ACCESS_DENIED"),
        (4, "REVOKED"),
        (5, "NOT_FOUND"),
        (6, "INVALID_ARGS"),
        (7, "NO_MEMORY"),
        (8, "PEER_CLOSED"),
        (9, "TIMED_OUT"),
    ];
    assert_eq!(Status::ALL.len(), want.len());
    for (status, (code, name)) in Status::ALL.iter().zip(want) {
        assert_eq!(*status as u32, code);
        assert_eq!(status.name(), name);
        assert_eq!(Status::of_code(code), Some(*status));
    }
    assert_eq!(Status::of_code(10), None);
}

#[test]
fn a_failing_call_returns_the_negated_code() {
    assert_eq!(Status::InvalidArgs.as_return(), (-6i64) as u64);
    assert_eq!(Status::Ok.as_return(), 0);
    for status in Status::ALL {
        assert_eq!(Status::of_return(status.as_return()), Some(status));
    }
    // A positive result is a value, not a status.
    assert_eq!(Status::of_return(4096), Some(Status::Ok));
    assert_eq!(Status::of_return((-10i64) as u64), None);
}

#[test]
fn rights_are_single_bits_0_to_11() {
    use rights::*;
    let all = [
        READ, WRITE, MAP, LOOKUP, GRANT, EXECUTE, DUPLICATE, TRANSFER, INSPECT, INSPECT_REGISTERS,
        REVOKE, KILL,
    ];
    for (bit, right) in all.iter().enumerate() {
        assert_eq!(*right, 1 << bit);
    }
}

#[test]
fn limits_and_layout() {
    assert_eq!(FIRST_HANDLE, 0x1000);
    assert_eq!(DEBUG_WRITE_MAX, 256);
    assert_eq!(DEBUG_BUDGET_PER_SECOND, 4096);
    assert_eq!(MEM_ALLOC_MAX, 1 << 20);
    assert_eq!(USER_IMAGE_FIRST, 0x40_0000);
    assert_eq!(USER_IMAGE_END, 0x8000_0000);
    assert_eq!(USER_HEAP_BASE, 0x1_0000_0000);
    assert_eq!(USER_STACK_TOP, 0x7FFF_FFFF_F000);
    assert_eq!(USER_STACK_SIZE, 65536);
    assert_eq!(DEFAULT_MEM_LIMIT, 16 << 20);
    assert_eq!(TICK_NS, 10_000_000);
}

#[test]
fn signals_deadlines_and_message_limits() {
    assert_eq!((signals::READABLE, signals::PEER_CLOSED, signals::EXITED), (1, 2, 4));
    assert_eq!((DEADLINE_NOW, DEADLINE_NEVER), (0, u64::MAX));
    assert_eq!((MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES), (65_536, 16));
    assert_eq!((QUEUE_MAX_MESSAGES, QUEUE_MAX_BYTES), (64, 262_144));
    assert_eq!((FILE_READ_MAX, WAIT_MANY_MAX, HANDLE_PAGE_SLOTS), (65_536, 32, 256));
    assert_eq!((MAX_HANDLES_APP, MAX_HANDLES_SYSTEM), (256, 4096));
    assert_eq!((CONSOLE_RING, SHELL_LINE_MAX), (256, 64));
}

#[test]
fn what_kernel_memory_costs() {
    assert_eq!((CHARGE_TABLE_PAGE, CHARGE_CHANNEL, CHARGE_GRANT), (4096, 512, 256));
    assert_eq!(message_charge(0, 0), 64);
    assert_eq!(message_charge(1, 0), 65);
    assert_eq!(message_charge(65_536, 0), 65_600);
    assert_eq!(message_charge(16, 2), 64 + 16 + 48);
}

#[test]
fn audit_and_broker_figures() {
    assert_eq!((AUDIT_MAIN_ENTRIES, AUDIT_DENIED_ENTRIES), (256, 64));
    assert_eq!((DENIED_PER_SECOND, AUDIT_PATH_MAX), (8, 128));
    assert_eq!((REQUESTS_PER_SECOND, GRANT_RECORDS, PERMD_RESTARTS_MAX), (8, 256, 5));
    assert_eq!((PIC_MASTER_MASK, CONSOLE_IRQ, CONSOLE_VECTOR), (0xEE, 4, 0x24));
    assert_eq!((PIC_MASTER_MASK_KEYBOARD, INPUT_IRQ, INPUT_VECTOR, INPUT_RING), (0xEC, 1, 0x21, 256));
    assert_eq!(PIC_MASTER_MASK_KEYBOARD, PIC_MASTER_MASK & !(1 << INPUT_IRQ));
}

#[test]
fn actors_actions_and_reasons_have_their_codes_and_names() {
    let actors = [
        (actor::PROMPT, 1, "prompt"),
        (actor::SHELL, 2, "shell"),
        (actor::WORKBENCH, 3, "workbench"),
        (actor::INIT, 4, "init"),
        (actor::PERMD, 5, "permd"),
        (actor::KERNEL, 6, "kernel"),
        (actor::POLICY_M3, 16, "policy:m3"),
        (actor::POLICY_M3_DUP, 17, "policy:m3-dup"),
        (actor::POLICY_M3_PROBER, 18, "policy:m3-prober"),
        (actor::POLICY_M3_BROKERKILL, 19, "policy:m3-brokerkill"),
    ];
    for (code, want, name) in actors {
        assert_eq!(code, want);
        assert_eq!(actor::name(code), Some(name));
    }
    for unknown in [0, 9, 15, 20, u32::MAX] {
        assert_eq!(actor::name(unknown), None);
    }
    assert!(actor::is_policy(16) && actor::is_policy(19));
    assert!(!actor::is_policy(15) && !actor::is_policy(20) && !actor::is_policy(actor::SHELL));

    assert_eq!((action::READ, action::name(1), action::name(0), action::name(6)), (1, Some("read"), None, None));

    let reasons = [
        (reason::NONE, 0, ""),
        (reason::BROKER_EXIT, 1, "broker-exit"),
        (reason::REQUESTER_EXIT, 2, "requester-exit"),
        (reason::BUSY, 3, "busy"),
        (reason::BAD_PATH, 4, "bad-path"),
        (reason::NO_FILE, 5, "no-file"),
        (reason::CONTROL_CLOSED, 6, "control-closed"),
    ];
    for (code, want, name) in reasons {
        assert_eq!(code, want);
        assert_eq!(reason::name(code), Some(name));
    }
    assert_eq!(reason::name(9), None);
}

#[test]
fn object_types_follow_the_order_of_the_table() {
    use object::*;
    assert_eq!([CHANNEL, DIR, FILE, GRANT, GRANT_CONTROL, PROCESS, DIAG, CONSOLE], [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn a_handle_value_is_slot_and_generation() {
    assert_eq!(handle_value(0, 1), Some(0x1000));
    assert_eq!(handle_value(2, 2), Some(0x2002));
    assert_eq!(handle_value(4095, 0xFFFFF), Some(u32::MAX));
    // Generation 0 and a slot or generation that does not fit name no handle.
    assert_eq!(handle_value(0, 0), None);
    assert_eq!(handle_value(4096, 1), None);
    assert_eq!(handle_value(0, 0x10_0000), None);
    assert_eq!((handle_slot(0x2003), handle_generation(0x2003)), (3, 2));
    assert_eq!(handle_value(0, 1), Some(FIRST_HANDLE));
}

#[test]
fn the_items_of_channel_write_and_wait_many_have_fixed_layouts() {
    let item = HandleItem { handle: 0x1002, rights: rights::READ };
    assert_eq!(HandleItem::SIZE, 8);
    assert_eq!(item.encode(), [0x02, 0x10, 0, 0, 1, 0, 0, 0]);
    assert_eq!(HandleItem::decode(&item.encode()), Some(item));
    assert_eq!(HandleItem::decode(&item.encode()[..7]), None);

    let wait = WaitItem { handle: 0x1000, signals: 3, observed: 2 };
    assert_eq!(WaitItem::SIZE, 16);
    assert_eq!(wait.encode(), [0, 0x10, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(WaitItem::decode(&wait.encode()), Some(wait));
    assert_eq!(WaitItem::decode(&wait.encode()[..15]), None);
}

/// A value `notes` could hold: a slot of an App table with a generation the
/// run can reach. The self-test's sweep covers every value below 8192.
fn holdable(value: u32) -> bool {
    handle_slot(value) < MAX_HANDLES_APP && (1..=64).contains(&handle_generation(value))
}

#[test]
fn the_guess_generator_is_fixed_and_meets_no_handle_notes_can_hold() {
    let mut state = guess::SEED;
    let mut values: Vec<u32> = (0..guess::COUNT).map(|_| guess::next(&mut state)).collect();
    assert_eq!(values.len(), 4096);
    // Pinned: a change of generator or seed changes the self-test's counts.
    assert_eq!(&values[..3], &guess::FIRST_THREE);
    assert!(values.iter().all(|&v| v >= 8192), "a value falls inside the sweep");
    assert!(!values.iter().any(|&v| holdable(v)), "a value could be a real handle");
    values.sort_unstable();
    values.dedup();
    assert_eq!(values.len(), 4096, "a value repeats");
}
