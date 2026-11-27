//! Step D of docs/11 section 11: one program sends itself a message with a
//! handle and uses every call of that step once: `channel_create`,
//! `channel_write`, `channel_read`, `wait`, `wait_many` and
//! `handle_duplicate`. It prints `CHAN_OK`, or the first step that went
//! wrong. The row of the manifest that packs it exists for that step only.

#![no_std]
#![no_main]

use libstill::abi::rights::{READ, TRANSFER, WRITE};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{DEADLINE_NEVER, DEADLINE_NOW, HandleItem, Status, TICK_NS, WaitItem};
use libstill::{
    ReadFailed, channel_create, channel_read, channel_write, clock, handle_close, handle_duplicate, out, wait,
    wait_many,
};

libstill::entry!(main);

/// Ends the program with the number of the step when `$ok` does not hold.
macro_rules! step {
    ($number:expr, $ok:expr) => {
        if !$ok {
            out!("CHAN_FAIL step={}", $number);
            return 1;
        }
    };
}

fn main() -> i32 {
    // 1. Two channels: four handles, lowest slots first.
    let first = channel_create();
    if let Err(status) = first {
        out!("CHAN_FAIL step=1 status={}", status.name());
        return 1;
    }
    let (a, b) = first.unwrap_or((0, 0));
    let Ok((c, d)) = channel_create() else {
        out!("CHAN_FAIL step=1 second");
        return 1;
    };
    step!(1, [a, b, c, d] == [0x1000, 0x1001, 0x1002, 0x1003]);

    // 2. Nothing is queued: a wait that may not block times out.
    step!(2, wait(b, READABLE, DEADLINE_NOW) == Err(Status::TimedOut));
    step!(2, wait(b, 0, DEADLINE_NOW) == Err(Status::InvalidArgs));

    // 3. A message with one handle: an end of the other channel.
    let item = HandleItem { handle: c, rights: READ | WRITE | TRANSFER };
    step!(3, channel_write(a, b"hello", &[item]) == Status::Ok);
    // The handle left this table.
    step!(3, channel_write(c, b"x", &[]) == Status::BadHandle);
    step!(3, wait(b, READABLE | PEER_CLOSED, DEADLINE_NEVER) == Ok(READABLE));

    // 4. A buffer that is too small is told the sizes, and the message stays.
    let mut small = [0u8; 2];
    let failed = ReadFailed { status: Status::InvalidArgs, bytes: 5, handles: 1 };
    step!(4, channel_read(b, &mut small, &mut []) == Err(failed));

    // 5. The message arrives whole; the handle has a new value in slot 2.
    let mut buf = [0u8; 16];
    let mut handles = [0u32; 2];
    step!(5, channel_read(b, &mut buf, &mut handles) == Ok((5, 1)));
    step!(5, &buf[..5] == b"hello" && handles[0] == 0x2002);
    let c = handles[0];

    // 6. The end that travelled still works.
    step!(6, channel_write(d, b"x", &[]) == Status::Ok);
    let mut items = [
        WaitItem { handle: b, signals: READABLE, observed: 0 },
        WaitItem { handle: c, signals: READABLE, observed: 0 },
    ];
    step!(6, wait_many(&mut items, DEADLINE_NEVER) == Ok(1));
    step!(6, items[0].observed == 0 && items[1].observed == READABLE);
    step!(6, channel_read(c, &mut buf, &mut []) == Ok((1, 0)));
    step!(6, wait_many(&mut [], DEADLINE_NOW) == Err(Status::InvalidArgs));

    // 7. A wait with a deadline blocks until the clock reaches it.
    let start = clock();
    step!(7, wait(c, READABLE, start + 3 * TICK_NS) == Err(Status::TimedOut));
    step!(7, clock() - start >= 3 * TICK_NS);

    // 8. A channel end cannot be duplicated, and a closed end is seen.
    step!(8, handle_duplicate(b, READ) == Err(Status::AccessDenied));
    step!(8, handle_close(a) == Status::Ok && handle_close(a) == Status::BadHandle);
    step!(8, wait(b, PEER_CLOSED, DEADLINE_NEVER) == Ok(PEER_CLOSED));
    let closed = ReadFailed { status: Status::PeerClosed, bytes: 0, handles: 0 };
    step!(8, channel_read(b, &mut buf, &mut handles) == Err(closed));
    step!(8, channel_write(b, b"x", &[]) == Status::PeerClosed);

    out!("CHAN_OK");
    0
}
