//! The boot options `init` reads (docs/12 section 9.1).

use sk_init::{CONTRAST, has_option};

#[test]
fn an_option_is_a_whole_word_of_the_command_line() {
    assert!(has_option(b"ui.contrast=high", CONTRAST));
    assert!(has_option(b"test=m4-contrast ui.contrast=high", CONTRAST));
    assert!(has_option(b"ui.contrast=high qemu_exit=on", CONTRAST));
    assert!(has_option(b"a  ui.contrast=high", CONTRAST));
    let odd: [&[u8]; 8] = [
        b"",
        b"ui.contrast=higher",
        b"xui.contrast=high",
        b"ui.contrast=",
        b"ui.contrast=low",
        b"UI.CONTRAST=HIGH",
        b"test=ui.contrast=high",
        b"ui.contrast=high,debug=registers",
    ];
    for cmdline in odd {
        assert!(!has_option(cmdline, CONTRAST), "{:?}", core::str::from_utf8(cmdline));
    }
    // No word is the empty one.
    assert!(!has_option(b"a b", b""));
    assert!(!has_option(b"", b""));
}
