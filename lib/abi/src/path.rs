//! The one check of a path below a directory (docs/11 section 8.5). The
//! kernel applies it in `dir_open`; `permd` applies it to what follows the
//! leading `/` of a request.

/// Longest name: the limit of a path in `BOOTFS.IMG`.
pub const PATH_MAX: usize = 64;

/// Why a name is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadPath {
    Empty,
    TooLong,
    /// A byte outside `0x21`-`0x7E`.
    Byte,
    Backslash,
    LeadingSlash,
    TrailingSlash,
    /// Two `/` in a row.
    EmptyComponent,
    /// A component `.`.
    Dot,
    /// A component `..`.
    DotDot,
}

/// Accepts 1 to 64 bytes, each in `0x21`-`0x7E` and none a backslash: components
/// separated by single `/`, none empty, none `.` or `..`, no `/` at either end.
pub fn check(path: &[u8]) -> Result<(), BadPath> {
    if path.is_empty() {
        return Err(BadPath::Empty);
    }
    if path.len() > PATH_MAX {
        return Err(BadPath::TooLong);
    }
    for &byte in path {
        if !(0x21..=0x7E).contains(&byte) {
            return Err(BadPath::Byte);
        }
        if byte == b'\\' {
            return Err(BadPath::Backslash);
        }
    }
    if path[0] == b'/' {
        return Err(BadPath::LeadingSlash);
    }
    if path[path.len() - 1] == b'/' {
        return Err(BadPath::TrailingSlash);
    }
    for component in path.split(|&byte| byte == b'/') {
        match component {
            b"" => return Err(BadPath::EmptyComponent),
            b"." => return Err(BadPath::Dot),
            b".." => return Err(BadPath::DotDot),
            _ => {}
        }
    }
    Ok(())
}
