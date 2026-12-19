//! The conversation as the Assistant's surface shows it (docs/13 section
//! 9.5): each row in as many lines as it takes, the newest at the bottom.
//!
//! The API these tests ask for, in `sk_assist::page`:
//!
//!   cell(&[u8]) -> usize                       the bytes of the first cell: a character, or one byte that is none
//!   wrap(text, cells) -> impl Iterator<Item = &[u8]>
//!   Shown { kind, first, text }
//!   page(&Talk, cells, room) -> impl Iterator<Item = Shown<'_>>     the last `room` lines, from the top
//!   outline(&Talk, cells, room, model, busy, out) -> usize          the outline of that surface (section 8.8)

use sk_assist::page::{Shown, cell, outline, page, wrap};
use sk_assist::talk::{Kind, Talk};
use sk_ui::outline::{OUTLINE_MAX, valid};

fn wrapped(text: &[u8], cells: usize) -> Vec<Vec<u8>> {
    wrap(text, cells).map(<[u8]>::to_vec).collect()
}

fn words(text: &str, cells: usize) -> Vec<String> {
    wrap(text.as_bytes(), cells).map(|line| String::from_utf8_lossy(line).into_owned()).collect()
}

#[test]
fn a_cell_is_a_character_or_one_byte_that_is_none() {
    assert_eq!(cell(b""), 0);
    assert_eq!(cell(b"ab"), 1);
    assert_eq!(cell("\u{e9}x".as_bytes()), 2);
    assert_eq!(cell("\u{20ac}".as_bytes()), 3);
    assert_eq!(cell("\u{1f600}!".as_bytes()), 4);
    // A character that is cut short, a byte that begins none, and one that goes on none.
    assert_eq!(cell(b"\xC3"), 1);
    assert_eq!(cell(b"\xC3\x28"), 1);
    assert_eq!(cell(b"\xFF\xFF"), 1);
    assert_eq!(cell(b"\xA9a"), 1);
    assert_eq!(cell(b"\xE2\x82"), 1);
}

#[test]
fn a_text_that_fits_is_one_line() {
    assert_eq!(words("hello", 10), ["hello"]);
    assert_eq!(words("exactly 10", 10), ["exactly 10"]);
    // A text with nothing in it is a line too: its row is there.
    assert_eq!(words("", 10), [""]);
}

#[test]
fn a_line_break_begins_a_line_and_one_at_the_end_adds_none() {
    assert_eq!(words("a\nb\r\n\nc", 10), ["a", "b", "", "c"]);
    assert_eq!(words("a\n", 10), ["a"]);
    assert_eq!(words("a\r\n", 10), ["a"]);
    assert_eq!(words("a\n\n", 10), ["a", ""]);
    assert_eq!(words("\n", 10), [""]);
    // A break after a line that is exactly full adds no empty line.
    assert_eq!(words("abcdefghij\nk", 10), ["abcdefghij", "k"]);
    assert_eq!(words("abcdefghij\r\nk", 10), ["abcdefghij", "k"]);
    // A carriage return alone is a character like another.
    assert_eq!(words("a\rb", 10), ["a\rb"]);
}

#[test]
fn a_long_line_breaks_at_its_last_space_or_at_the_cell() {
    assert_eq!(words("the quick brown fox", 10), ["the quick", "brown fox"]);
    assert_eq!(words("the quick brown fox jumps", 9), ["the quick", "brown fox", "jumps"]);
    // The line is full where a space follows: the space is not drawn.
    assert_eq!(words("abcdefghij klm", 10), ["abcdefghij", "klm"]);
    // No space to break at.
    assert_eq!(words("abcdefghijklm", 10), ["abcdefghij", "klm"]);
    assert_eq!(words("abcdefghijklmnopqrstuvwxyz", 10), ["abcdefghij", "klmnopqrst", "uvwxyz"]);
    // Only the one space at the break goes.
    assert_eq!(words("ab  cd", 3), ["ab ", "cd"]);
    assert_eq!(words("abc   d", 3), ["abc", "  d"]);
    // A space that begins the line is no place to break it: the line would be empty.
    assert_eq!(words(" abcdef", 3), [" ab", "cde", "f"]);
}

#[test]
fn a_line_is_counted_in_cells_and_never_cut_inside_a_character() {
    assert_eq!(words("\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}", 2), ["\u{e9}\u{e9}", "\u{e9}\u{e9}", "\u{e9}"]);
    assert_eq!(words("a\u{20ac}b\u{20ac}", 3), ["a\u{20ac}b", "\u{20ac}"]);
    assert_eq!(wrapped(b"\xFF\xFF\xFF", 2), [b"\xFF\xFF".to_vec(), b"\xFF".to_vec()]);
}

#[test]
fn a_surface_too_narrow_for_a_cell_still_ends() {
    assert_eq!(words("abc", 0), ["a", "b", "c"]);
    assert_eq!(words("a b", 1), ["a", "b"]);
}

#[test]
fn every_byte_is_in_a_line_or_is_the_break_between_two() {
    let text = b"One line that is long enough to wrap twice or more.\nA second\r\n\n  and  a  third with spaces  ";
    for cells in 1..40 {
        let lines = wrapped(text, cells);
        let kept: usize = lines.iter().map(Vec::len).sum();
        // What is not in a line is a space, a line break or `\r\n` between two lines.
        let breaks = lines.len() - 1;
        assert!(kept <= text.len() && text.len() <= kept + 2 * breaks, "cells={cells}");
        assert!(lines.iter().all(|line| line.len() <= cells && !line.contains(&b'\n')), "cells={cells}");
    }
}

fn shown(talk: &Talk, cells: usize, room: usize) -> Vec<(Kind, bool, String)> {
    page(talk, cells, room)
        .map(|Shown { kind, first, text }| (kind, first, String::from_utf8_lossy(text).into_owned()))
        .collect()
}

fn line(kind: Kind, first: bool, text: &str) -> (Kind, bool, String) {
    (kind, first, text.to_string())
}

#[test]
fn a_conversation_with_no_row_shows_nothing() {
    assert!(shown(&Talk::new(), 20, 10).is_empty());
}

#[test]
fn the_rows_are_shown_in_their_order_each_in_its_lines() {
    let mut talk = Talk::new();
    talk.push(Kind::You, b"open the welcome note");
    talk.push(Kind::Done, b"Started Notes");
    talk.push(Kind::Model, b"Done.\nIt says hello.");
    let want = [
        line(Kind::You, true, "open the"),
        line(Kind::You, false, "welcome note"),
        line(Kind::Done, true, "Started Notes"),
        line(Kind::Model, true, "Done."),
        line(Kind::Model, false, "It says hello."),
    ];
    assert_eq!(shown(&talk, 14, 10), want);
    // The room is exactly what they need.
    assert_eq!(shown(&talk, 14, 5), want);
}

#[test]
fn with_less_room_the_oldest_lines_go_also_from_inside_a_row() {
    let mut talk = Talk::new();
    talk.push(Kind::You, b"open the welcome note");
    talk.push(Kind::Done, b"Started Notes");
    talk.push(Kind::Model, b"Done.\nIt says hello.");
    assert_eq!(
        shown(&talk, 14, 4),
        [
            line(Kind::You, false, "welcome note"),
            line(Kind::Done, true, "Started Notes"),
            line(Kind::Model, true, "Done."),
            line(Kind::Model, false, "It says hello."),
        ]
    );
    assert_eq!(shown(&talk, 14, 2), [line(Kind::Model, true, "Done."), line(Kind::Model, false, "It says hello.")]);
    assert_eq!(shown(&talk, 14, 1), [line(Kind::Model, false, "It says hello.")]);
    assert!(shown(&talk, 14, 0).is_empty());
}

#[test]
fn a_full_store_is_shown_from_its_newest_lines() {
    let mut talk = Talk::new();
    for i in 0..64 {
        talk.push(Kind::Note, format!("row {i}").as_bytes());
    }
    let lines = shown(&talk, 20, 3);
    assert_eq!(
        lines,
        [line(Kind::Note, true, "row 61"), line(Kind::Note, true, "row 62"), line(Kind::Note, true, "row 63")]
    );
    assert_eq!(shown(&talk, 20, 1000).len(), 64);
}

// ---- The outline ----------------------------------------------------------------------

/// The outline of a surface with a model that is not at work.
fn outlined(talk: &Talk, cells: usize, room: usize) -> String {
    let mut out = [0u8; OUTLINE_MAX];
    let len = outline(talk, cells, room, true, false, &mut out);
    assert!(valid(&out[..len]));
    String::from_utf8(out[..len].to_vec()).unwrap()
}

#[test]
fn the_outline_of_no_conversation_is_the_heading_and_the_field() {
    assert_eq!(outlined(&Talk::new(), 20, 10), "heading \"Assistant\" \"\"\nfield \"Message\" \"\" focus\n");
}

#[test]
fn a_field_that_takes_nothing_has_no_focus_and_work_under_way_is_said() {
    let mut out = [0u8; OUTLINE_MAX];
    let talk = Talk::new();
    let len = outline(&talk, 20, 10, false, false, &mut out);
    assert_eq!(&out[..len], b"heading \"Assistant\" \"\"\nfield \"Message\" \"\"\n");
    let len = outline(&talk, 20, 10, true, true, &mut out);
    assert_eq!(
        String::from_utf8_lossy(&out[..len]),
        "heading \"Assistant\" \"\"\ntext \"Status\" \"Working\"\nfield \"Message\" \"\" focus\n"
    );
}

#[test]
fn every_line_shown_is_a_text_under_the_word_of_its_row() {
    let mut talk = Talk::new();
    talk.push(Kind::You, b"open the welcome note");
    talk.push(Kind::Done, b"Started Notes");
    talk.push(Kind::Model, b"Done.\n\nIt says \"hello\".");
    talk.push(Kind::Note, b"No model is connected");
    assert_eq!(
        outlined(&talk, 14, 10),
        concat!(
            "heading \"Assistant\" \"\"\n",
            "text \"You\" \"open the\"\n",
            "text \"You\" \"welcome note\"\n",
            "text \"Done\" \"Started Notes\"\n",
            "text \"Model\" \"Done.\"\n",
            // A line with nothing in it is no control.
            "text \"Model\" \"It says\"\n",
            "text \"Model\" \"\\x22hello\\x22.\"\n",
            "text \"Note\" \"No model is\"\n",
            "text \"Note\" \"connected\"\n",
            "field \"Message\" \"\" focus\n",
        )
    );
    // Only what the surface has room for.
    assert_eq!(
        outlined(&talk, 14, 2),
        concat!(
            "heading \"Assistant\" \"\"\n",
            "text \"Note\" \"No model is\"\n",
            "text \"Note\" \"connected\"\n",
            "field \"Message\" \"\" focus\n",
        )
    );
}

/// Forty rows of `len` bytes, each beginning with its number.
fn long_talk(len: usize) -> Talk {
    let mut talk = Talk::new();
    for i in 0..40 {
        talk.push(Kind::Note, format!("{i:03}{}", "x".repeat(len - 3)).as_bytes());
    }
    talk
}

#[test]
fn an_outline_too_long_leaves_out_the_oldest_lines_and_keeps_the_field() {
    // The heading takes 23 bytes, the field 25 and a line of 322 bytes 337, and four bytes stay free for the
    // line `cut`: twelve lines fill the outline to the byte.
    let text = outlined(&long_talk(322), 322, 40);
    assert_eq!(text.len(), OUTLINE_MAX - 4);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 14);
    assert_eq!(lines[0], "heading \"Assistant\" \"\"");
    assert!(lines[1].starts_with("text \"Note\" \"028x"));
    assert!(lines[12].starts_with("text \"Note\" \"039x"));
    assert_eq!(lines[13], "field \"Message\" \"\" focus");
    assert!(!text.contains("cut"));
    // One byte more in each line, and one line fewer fits.
    let text = outlined(&long_talk(323), 323, 40);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 13);
    assert!(lines[1].starts_with("text \"Note\" \"029x"));
    assert!(lines[11].starts_with("text \"Note\" \"039x"));
    assert_eq!(lines[12], "field \"Message\" \"\" focus");
}

#[test]
fn a_buffer_without_room_for_the_field_gets_an_outline_that_says_it_is_cut() {
    let mut talk = Talk::new();
    talk.push(Kind::You, b"hello");
    let mut out = [0u8; 30];
    let len = outline(&talk, 20, 10, true, false, &mut out);
    assert_eq!(&out[..len], b"heading \"Assistant\" \"\"\ncut\n");
    assert!(valid(&out[..len]));
    assert_eq!(outline(&talk, 20, 10, true, false, &mut []), 0);
}
