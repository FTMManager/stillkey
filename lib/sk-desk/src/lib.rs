//! The rules of `desktop` and the Workbench as pure code (docs/12 section
//! 3): no `unsafe`, no call into the kernel, tested on the host. This is its
//! first part: where the bands of the first frame are.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod keys;
pub mod layout;
