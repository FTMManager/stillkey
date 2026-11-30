//! A line of text of a fixed greatest length.

use core::fmt::Write;

use sk_ui::buf::Buf;

#[test]
fn text_is_added_and_read_back() {
    let mut buf: Buf<16> = Buf::new();
    assert!(buf.is_empty() && buf.as_str().is_empty() && !buf.cut());
    assert!(buf.push_str("up "));
    assert!(buf.push('0') && buf.push('2'));
    assert_eq!((buf.as_str(), buf.len(), buf.is_empty(), buf.cut()), ("up 02", 5, false, false));
    assert!(buf.push_str(""));
    buf.clear();
    assert_eq!((buf.as_str(), buf.len()), ("", 0));
    assert_eq!(Buf::<4>::default().as_str(), "");
}

#[test]
fn what_does_not_fit_is_left_out_and_no_character_is_kept_in_part() {
    // The middle dot is two bytes.
    let mut buf: Buf<5> = Buf::new();
    assert!(!buf.push_str("ab\u{b7}cd"));
    assert_eq!((buf.as_str(), buf.len(), buf.cut()), ("ab\u{b7}c", 5, true));

    let mut buf: Buf<3> = Buf::new();
    assert!(!buf.push_str("ab\u{b7}"));
    assert_eq!((buf.as_str(), buf.cut()), ("ab", true));
    // The text stays the beginning of what was written: nothing is added
    // after a cut, even what would fit.
    assert!(!buf.push('x') && !buf.push_str("y"));
    assert_eq!(buf.as_str(), "ab");

    let mut none: Buf<0> = Buf::new();
    assert!(!none.push('a') && none.push_str("").eq(&false));
    assert_eq!(none.as_str(), "");
}

#[test]
fn formatted_text_is_written_and_never_fails() {
    let mut buf: Buf<32> = Buf::new();
    write!(buf, "{} of {} MiB", 19, 256).unwrap();
    assert_eq!(buf.as_str(), "19 of 256 MiB");
    write!(buf, " \u{b7} {:02}:{:02}", 2, 14).unwrap();
    assert_eq!(buf.as_str(), "19 of 256 MiB \u{b7} 02:14");

    let mut short: Buf<4> = Buf::new();
    assert!(write!(short, "{}", 123456).is_ok());
    assert_eq!((short.as_str(), short.cut()), ("1234", true));
}

#[test]
fn the_last_character_is_taken_off() {
    let mut buf: Buf<4> = Buf::new();
    buf.push_str("a\u{b7}bc");
    assert!(buf.cut());
    assert_eq!(buf.pop(), Some('b'));
    assert!(!buf.cut(), "there is room again");
    assert_eq!(buf.pop(), Some('\u{b7}'));
    assert_eq!((buf.as_str(), buf.len()), ("a", 1));
    assert!(buf.push_str("xyz"));
    assert_eq!(
        (buf.pop(), buf.pop(), buf.pop(), buf.pop(), buf.pop()),
        (Some('z'), Some('y'), Some('x'), Some('a'), None)
    );
}

#[test]
fn two_lines_are_equal_when_their_text_is() {
    let mut a: Buf<8> = Buf::new();
    let mut b: Buf<8> = Buf::new();
    a.push_str("same");
    b.push_str("samexyz");
    assert_ne!(a, b);
    for _ in 0..3 {
        b.pop();
    }
    assert_eq!(a, b, "the bytes behind the text do not count");
    assert_eq!(format!("{a:?}"), "\"same\"");
}
