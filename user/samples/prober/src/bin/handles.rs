//! Probe `handles` (docs/10 section 9; docs/11 D-K-20): a program whose one
//! handle is its bootstrap channel tries 12288 handle values, twice each: 0
//! to 8191, which holds its own `0x1000`, and 4096 others. On its own
//! handle `diag_read` is `WRONG_TYPE` and `handle_close` then closes it;
//! every other call must be refused with `BAD_HANDLE`.

#![no_std]
#![no_main]

use libstill::abi::Status;
use libstill::abi::diag::KIND_PROCESSES;
use libstill::{diag_read, handle_close, out};

libstill::entry!(main);

fn main() -> i32 {
    let mut buf = [0u8; 64];
    let (mut bad, mut wrong, mut ok) = (0u32, 0u32, 0u32);
    let mut probe = |handle: u32| {
        let read = diag_read(handle, KIND_PROCESSES, 0, buf.as_mut_ptr(), buf.len()).0;
        // A result that is none of the three is counted nowhere, and the
        // sum of the line shows it.
        for result in [Status::of_return(read), Some(handle_close(handle))] {
            match result {
                Some(Status::BadHandle) => bad += 1,
                Some(Status::WrongType) => wrong += 1,
                Some(Status::Ok) => ok += 1,
                _ => {}
            }
        }
    };
    for handle in 0..8192 {
        probe(handle);
    }
    // xorshift32.
    let mut x: u32 = 0x2545_F491;
    for _ in 0..4096 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        probe(x);
    }
    out!("handles calls=24576 bad_handle={} wrong_type={} ok={}", bad, wrong, ok);
    0
}
