//! `assist-probe` (docs/13 section 9.6): an app declared Outside that tries
//! what a delegate must not reach. As yet it takes its launch message, says
//! what came with it, and waits: it has no window and tries nothing.

#![no_std]
#![no_main]

use libstill::abi::msg::{LAUNCH_MODEL, LAUNCH_WINDOW, MAX_MESSAGE, Msg};
use libstill::abi::signals::PEER_CLOSED;
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE};
use libstill::{out, recv, wait};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;

fn main() -> i32 {
    // Its request channel, its model channel and its window channel, in
    // this order, each when there is one (docs/13 section 9.1).
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 3];
    let (flags, count) = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), count)) => (flags, count),
        _ => {
            out!("PROBE error=\"no launch message\"");
            return 1;
        }
    };
    let (model, window) = (u32::from(flags & LAUNCH_MODEL != 0), u32::from(flags & LAUNCH_WINDOW != 0));
    out!("PROBE launch handles={count} model={model} window={window}");
    loop {
        // `init` never closes its end: this waits for good.
        let _ = wait(BOOTSTRAP, PEER_CLOSED, DEADLINE_NEVER);
    }
}
