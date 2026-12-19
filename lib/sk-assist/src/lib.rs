//! What `modeld`, the Assistant and `assist-probe` decide, without their
//! system calls (docs/13 sections 9.4 to 9.6): each is a state its program asks and
//! tells, so that a host test can ask and tell it the same things.

#![no_std]
#![forbid(unsafe_code)]

pub mod agent;
pub mod entry;
pub mod page;
pub mod probe;
pub mod serve;
pub mod talk;
pub mod typed;
