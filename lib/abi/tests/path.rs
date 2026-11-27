//! Every refusal of docs/11 section 8.5 has a test here; the kernel and the
//! broker both use this one check.

use stillkey_abi::path::{check, BadPath, PATH_MAX};

#[test]
fn ordinary_paths_pass() {
    for path in ["docs/welcome.txt", "a", "bin/init", "a/b/c", "x.y/..z", "...", "a/.b", "docs/~!@#$%^&*()"] {
        assert_eq!(check(path.as_bytes()), Ok(()), "{path}");
    }
    assert_eq!(PATH_MAX, 64);
    assert_eq!(check(&[b'a'; 64]), Ok(()));
}

#[test]
fn an_empty_or_too_long_name_is_refused() {
    assert_eq!(check(b""), Err(BadPath::Empty));
    assert_eq!(check(&[b'a'; 65]), Err(BadPath::TooLong));
    assert_eq!(check(&[b'/'; 65]), Err(BadPath::TooLong));
}

#[test]
fn a_byte_outside_the_printable_range_is_refused() {
    for byte in [0x00, 0x1F, 0x20, 0x7F, 0x80, 0xFF, b'\n', b'\t'] {
        assert_eq!(check(&[b'a', byte, b'b']), Err(BadPath::Byte), "{byte:#x}");
    }
    assert_eq!(check(&[b'a', 0x21, 0x7E]), Ok(()));
}

#[test]
fn a_backslash_is_refused() {
    assert_eq!(check(b"docs\\welcome.txt"), Err(BadPath::Backslash));
}

#[test]
fn a_slash_at_either_end_is_refused() {
    assert_eq!(check(b"/docs/welcome.txt"), Err(BadPath::LeadingSlash));
    assert_eq!(check(b"/"), Err(BadPath::LeadingSlash));
    assert_eq!(check(b"docs/"), Err(BadPath::TrailingSlash));
}

#[test]
fn an_empty_component_is_refused() {
    assert_eq!(check(b"docs//welcome.txt"), Err(BadPath::EmptyComponent));
}

#[test]
fn dot_and_dot_dot_components_are_refused_wherever_they_stand() {
    for path in [".", "./a", "a/.", "a/./b"] {
        assert_eq!(check(path.as_bytes()), Err(BadPath::Dot), "{path}");
    }
    for path in ["..", "../a", "a/..", "a/../b", "docs/../bin/init"] {
        assert_eq!(check(path.as_bytes()), Err(BadPath::DotDot), "{path}");
    }
}
