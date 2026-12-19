//! What `modeld` and the Assistant decide, without their system calls
//! (docs/13 sections 9.4 and 9.5): each is a state its program asks and
//! tells, so that a host test can ask and tell it the same things.

#![no_std]
#![forbid(unsafe_code)]

pub mod agent;
pub mod entry;
pub mod page;
pub mod serve;
pub mod talk;
pub mod typed;
