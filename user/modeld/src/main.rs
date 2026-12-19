//! `modeld` (docs/13 section 9.4): the one program that holds the `Link`.
//! As yet it takes its launch message, says what came with it, and waits:
//! the clients that `init` sends it stay in the queue of its bootstrap
//! channel, and none is served.

#![no_std]
#![no_main]

use libstill::abi::msg::{MAX_MESSAGE, Msg};
use libstill::abi::signals::PEER_CLOSED;
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE};
use libstill::{out, recv, wait};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;

fn main() -> i32 {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    let count = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { .. }), count)) => count,
        _ => {
            out!("SK:MODELD:FAILED step=launch");
            return 1;
        }
    };
    out!("SK:MODELD:START handles={count}");
    loop {
        // `init` never closes its end: this waits for good.
        let _ = wait(BOOTSTRAP, PEER_CLOSED, DEADLINE_NEVER);
    }
}
