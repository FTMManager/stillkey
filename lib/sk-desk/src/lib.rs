//! The rules of `desktop` and the Workbench as pure code (docs/12 section
//! 3): no `unsafe`, no call into the kernel, tested on the host. The key
//! decoder, every rectangle of the screens, the launcher and the shelf as a
//! model, the requests that wait and the sheet that asks, where a key goes, the
//! text copies, what `desktop` draws of its own, and what it answers to a
//! delegate (docs/13 section 8).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod bench;
pub mod bench_view;
pub mod control;
pub mod copies;
pub mod desk;
pub mod keys;
pub mod launcher;
pub mod layout;
pub mod probe;
pub mod prompt;
pub mod route;
pub mod view;
