//! Probe `ask-flood` (docs/11 section 9): asks `permd` for a thousand
//! files that do not exist, as fast as the answers come. Each must be
//! refused, and the audit log must not grow by more than the kernel allows
//! one program in a second.

#![no_std]
#![no_main]

use libstill::abi::msg::{MAX_MESSAGE, Msg};
use libstill::abi::{FIRST_HANDLE, Status, action};
use libstill::{handle_close, out, recv, send};

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const REQUESTS: u32 = 1000;

/// Writes `/docs/none-<index>.txt` into `buf`. Returns its length.
fn path(index: u32, buf: &mut [u8; 32]) -> usize {
    const HEAD: &[u8] = b"/docs/none-";
    const TAIL: &[u8] = b".txt";
    let mut digits = [0u8; 10];
    let mut count = 0;
    let mut rest = index;
    loop {
        digits[count] = b'0' + (rest % 10) as u8;
        count += 1;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    let mut len = 0;
    let mut put = |byte: u8| {
        buf[len] = byte;
        len += 1;
    };
    HEAD.iter().for_each(|&byte| put(byte));
    digits[..count].iter().rev().for_each(|&byte| put(byte));
    TAIL.iter().for_each(|&byte| put(byte));
    len
}

/// Whether `permd` refused the request, with nothing but the refusal.
fn refused(request: u32, path: &[u8]) -> bool {
    if send(request, &Msg::Request { action: action::READ, path }, &[]) != Status::Ok {
        return false;
    }
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    match recv(request, &mut bytes, &mut handles) {
        Ok((Some(Msg::Reply { status }), 0)) => status == Status::AccessDenied as u32,
        Ok((_, count)) => {
            handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
            false
        }
        Err(_) => false,
    }
}

fn main() -> i32 {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    let request = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { .. }), 1)) => handles[0],
        _ => return 1,
    };
    let (mut denied, mut other) = (0u32, 0u32);
    for index in 0..REQUESTS {
        let mut buf = [0u8; 32];
        let len = path(index, &mut buf);
        if refused(request, &buf[..len]) {
            denied += 1;
        } else {
            other += 1;
        }
    }
    out!("PROBE ask-flood sent={} denied={} other={}", REQUESTS, denied, other);
    0
}
