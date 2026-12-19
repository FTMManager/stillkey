//! The rules of the permission broker `permd`, without its system calls
//! (docs/11 sections 8.12 and 9): who may ask and how often, what a test
//! policy decides, and the table of the grants it issued. For a program
//! declared Outside a request is a list of lines (docs/13 section 9.2).

#![no_std]
#![forbid(unsafe_code)]

pub mod admin;
pub mod clients;
pub mod lines;
pub mod operator;
pub mod policy;

/// The longest path a request can name: `/` and a path of the image.
pub const PATH_MAX: usize = stillkey_abi::path::PATH_MAX + 1;

/// A well-formed path as an app names it: `/`, then a path that
/// `stillkey_abi::path::check` accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path {
    len: u8,
    bytes: [u8; PATH_MAX],
}

impl Path {
    pub const EMPTY: Path = Path { len: 0, bytes: [0; PATH_MAX] };

    /// `None` for anything that is not well formed.
    pub fn of(bytes: &[u8]) -> Option<Path> {
        let below = bytes.strip_prefix(b"/")?;
        stillkey_abi::path::check(below).ok()?;
        let mut path = Path::EMPTY;
        path.bytes[..bytes.len()].copy_from_slice(bytes);
        path.len = bytes.len() as u8;
        Some(path)
    }

    /// With the leading `/`: what a person sees and the audit log records.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    /// Without the leading `/`: the name below the root directory.
    pub fn below_root(&self) -> &[u8] {
        self.bytes().get(1..).unwrap_or(&[])
    }
}
