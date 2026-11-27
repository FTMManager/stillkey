//! Probe `chan-flood` (docs/11 section 9): takes every channel it can get,
//! fills one queue with small messages, then fills queues with the largest
//! messages until its memory limit stops it. It keeps all of that and
//! sleeps, so that the rest of the system is seen to work beside it.

#![no_std]
#![no_main]

use libstill::abi::msg::{EVENT_FLOOD_IN_PLACE, MAX_MESSAGE, Msg};
use libstill::abi::{FIRST_HANDLE, MAX_HANDLES_APP, MESSAGE_MAX_BYTES, QUEUE_MAX_BYTES, Status};
use libstill::{alloc_bytes, channel_create, channel_write, handle_close, out, recv, send, sleep};

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const MINUTE_NS: u64 = 60_000_000_000;
/// More channels than a table of handles has room for.
const CHANNELS_MAX: usize = MAX_HANDLES_APP as usize / 2;
/// How many of the largest messages one queue takes.
const BIG_PER_END: u64 = QUEUE_MAX_BYTES / MESSAGE_MAX_BYTES;
/// Where the probe gives up on a kernel that never says no.
const TOO_MANY: u32 = 4096;

/// Writes `bytes` to `end` until the kernel refuses, at most `most` times.
/// Returns how many it took and the refusal, `OK` when there was none.
fn fill(end: u32, bytes: &[u8], most: u32) -> (u32, Status) {
    for sent in 0..most {
        match channel_write(end, bytes, &[]) {
            Status::Ok => {}
            refusal => return (sent, refusal),
        }
    }
    (most, Status::Ok)
}

fn main() -> i32 {
    // The launch message and the channel to `permd`: with it the probe holds
    // two handles, and 254 places are free.
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    if !matches!(recv(BOOTSTRAP, &mut bytes, &mut handles), Ok((Some(Msg::Launch { .. }), 1))) {
        return 1;
    }
    let Some(big) = alloc_bytes(MESSAGE_MAX_BYTES as usize) else {
        return 1;
    };

    // 1: channels until the table of handles is full.
    let mut ends = [(0u32, 0u32); CHANNELS_MAX];
    let mut channels = 0;
    let create = loop {
        if channels == CHANNELS_MAX {
            break Status::Ok;
        }
        match channel_create() {
            Ok(pair) => {
                ends[channels] = pair;
                channels += 1;
            }
            Err(refusal) => break refusal,
        }
    };
    if channels < 2 {
        return 1;
    }

    // 2: one-byte messages to a channel nobody reads.
    let (small, write) = fill(ends[0].0, &[0x5a], TOO_MANY);

    // 3: the largest messages, a full queue for each end of the other
    // channels in turn. The last channel stays empty.
    let mut sent = 0u32;
    let mut big_write = Status::Ok;
    'ends: for &(near, far) in &ends[1..channels - 1] {
        for end in [near, far] {
            let (took, refusal) = fill(end, big, BIG_PER_END as u32);
            sent += took;
            if refusal != Status::Ok {
                big_write = refusal;
                break 'ends;
            }
        }
    }

    // What an empty channel cost comes back, which pays for one more message.
    let (near, far) = ends[channels - 1];
    handle_close(near);
    handle_close(far);
    out!(
        "PROBE chan-flood channels={} create={} small={} write={} big={} big_write={}",
        channels,
        create.name(),
        small,
        write.name(),
        sent,
        big_write.name()
    );
    let told = send(BOOTSTRAP, &Msg::TestEvent { code: EVENT_FLOOD_IN_PLACE }, &[]);
    if told != Status::Ok {
        out!("PROBE chan-flood event={}", told.name());
    }
    loop {
        sleep(MINUTE_NS);
    }
}
