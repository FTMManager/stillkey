//! The Workbench (docs/12 section 9.5). This is its place and no more: it
//! takes its launch message, has its window channel, and gives the screen
//! back at `Esc`. What it shows comes with the step after the prompt.

#![no_std]
#![no_main]

use libstill::abi::keys::{ESC, STATE_DOWN};
use libstill::abi::msg::{MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE, WaitItem};
use libstill::window::{Event, Window};
use libstill::{handle_close, out, recv, wait_many};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;

fn main() -> i32 {
    // The launch message brings, in the order of docs/12 section 8.5, the
    // window channel, the diagnostics, the grant-admin channel and the
    // process-control channel. The last three stay open, and unused until
    // the Workbench shows something.
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 4];
    let window = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { .. }), 4)) => Window::of(handles[0]),
        _ => {
            out!("SK:WORKBENCH:FAILED step=launch");
            return 1;
        }
    };

    let mut from_init = true;
    loop {
        let mut items = [
            WaitItem { handle: window.channel(), signals: READABLE | PEER_CLOSED, observed: 0 },
            WaitItem { handle: BOOTSTRAP, signals: READABLE | PEER_CLOSED, observed: 0 },
        ];
        let count = if from_init { 2 } else { 1 };
        if wait_many(&mut items[..count], DEADLINE_NEVER).is_err() {
            out!("SK:WORKBENCH:FAILED step=wait");
            return 1;
        }
        while let Some(event) = window.poll() {
            match event {
                // `Esc` on the top level: what was in front comes back.
                Event::Key { key: ESC, state: STATE_DOWN, .. } => _ = window.leave(),
                // Without `desktop` there is nobody to show anything to.
                Event::Closed => return 0,
                _ => {}
            }
        }
        if count == 2 && items[1].observed != 0 {
            // `init` sends the channel of a `permd` that was started again.
            // Nothing uses it yet.
            let mut handles = [0u32; 4];
            match recv(BOOTSTRAP, &mut bytes, &mut handles) {
                Ok((_, came)) => handles[..came].iter().for_each(|&handle| _ = handle_close(handle)),
                Err(_) => from_init = false,
            }
        }
    }
}
