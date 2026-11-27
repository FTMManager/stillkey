//! `shell` (docs/11 section 9): the operator's shell on the serial console.
//! For now it takes what `init` hands it, says that it is there, and waits.

#![no_std]
#![no_main]

use libstill::abi::msg::Msg;
use libstill::abi::signals::PEER_CLOSED;
use libstill::abi::{DEADLINE_NEVER, FIRST_HANDLE};
use libstill::{out, recv, wait};

libstill::entry!(main);

fn main() -> i32 {
    // The launch message: the console, the diagnostics, the deciding end of
    // the prompt channel and this side of the grant-admin channel.
    let mut bytes = [0u8; libstill::abi::msg::MAX_MESSAGE];
    let mut handles = [0u32; 4];
    match recv(FIRST_HANDLE, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { .. }), 4)) => {}
        _ => {
            out!("SK:SHELL:ERROR text=\"no launch message\"");
            return 1;
        }
    }
    out!("SK:SHELL:READY");
    // `init` keeps the far end for as long as the system runs.
    loop {
        let _ = wait(FIRST_HANDLE, PEER_CLOSED, DEADLINE_NEVER);
    }
}
