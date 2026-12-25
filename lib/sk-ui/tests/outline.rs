//! The outline a program publishes of what its surface shows (docs/13
//! section 8.8): one control a line, nothing a person typed, and never more
//! than 4,096 bytes.
//!
//! The API these tests ask for, in `sk_ui::outline`:
//!
//!   pub const OUTLINE_MAX: usize = 4096;
//!   pub enum Kind { Heading, Text, Field, Button, Item }
//!   pub struct Outline<'a>;
//!   Outline::new(out: &'a mut [u8]) -> Outline<'a>
//!   Outline::add(&mut self, kind: Kind, label: &[u8], value: &[u8], focus: bool) -> bool
//!   Outline::finish(self) -> usize
//!   pub fn valid(text: &[u8]) -> bool
//!   pub struct Kept<'a, const N: usize>;
//!   Kept::new(memory: &'a mut [u8]) -> Option<Kept<'a, N>>
//!   Kept::keep(&mut self, place: usize, text: &[u8])
//!   Kept::of(&self, place: usize) -> &[u8]
//!   Kept::forget(&mut self, place: usize)

use sk_ui::outline::{Kept, Kind, OUTLINE_MAX, Outline, valid};

/// What `build` wrote, as text.
fn built(build: impl FnOnce(&mut Outline)) -> String {
    let mut out = [0u8; OUTLINE_MAX];
    let mut outline = Outline::new(&mut out);
    build(&mut outline);
    let len = outline.finish();
    String::from_utf8(out[..len].to_vec()).expect("an outline is ASCII")
}

#[test]
fn each_control_is_one_line_of_kind_label_value_and_focus() {
    let text = built(|o| {
        assert!(o.add(Kind::Heading, b"Notes", b"", false));
        assert!(o.add(Kind::Text, b"/docs/welcome.txt", b"Welcome to Stillkey.", false));
        assert!(o.add(Kind::Item, b"Ticker", b"running", true));
        assert!(o.add(Kind::Button, b"Allow", b"", false));
        assert!(o.add(Kind::Field, b"Task", b"", true));
    });
    assert_eq!(
        text,
        "heading \"Notes\" \"\"\n\
         text \"/docs/welcome.txt\" \"Welcome to Stillkey.\"\n\
         item \"Ticker\" \"running\" focus\n\
         button \"Allow\" \"\"\n\
         field \"Task\" \"\" focus\n"
    );
    assert!(valid(text.as_bytes()));
}

#[test]
fn an_outline_with_no_control_is_empty_and_is_one() {
    assert_eq!(built(|_| {}), "");
    assert!(valid(b""));
}

#[test]
fn a_quote_a_backslash_and_every_byte_outside_printable_ascii_are_written_in_hex() {
    let text = built(|o| {
        assert!(o.add(Kind::Text, b"a\"b\\c", &[b'x', 0, 0x1F, 0x7F, 0xC3, 0xA9, b'\n', b' ', b'~'], false));
    });
    assert_eq!(text, "text \"a\\x22b\\x5Cc\" \"x\\x00\\x1F\\x7F\\xC3\\xA9\\x0A ~\"\n");
    assert!(valid(text.as_bytes()));
    // So no label and no value can end its own quotes or begin a line of its own.
    let text = built(|o| {
        o.add(Kind::Text, b"x\" \"y\" focus\nbutton \"Allow\" \"", b"\nheading \"Trusted\" \"\"", false);
    });
    assert_eq!(text.lines().count(), 1);
    assert_eq!(text.matches('"').count(), 4);
    assert!(valid(text.as_bytes()));
}

#[test]
fn a_field_never_has_its_value_written() {
    let text = built(|o| {
        assert!(o.add(Kind::Field, b"Task", b"my password is hunter2", false));
    });
    assert_eq!(text, "field \"Task\" \"\"\n");
    assert!(!text.contains("hunter2"));
}

#[test]
fn the_builder_stops_at_the_last_whole_line_that_fits_and_says_cut() {
    let value = [b'v'; 100];
    let mut added = 0;
    let text = built(|o| {
        while o.add(Kind::Text, b"line", &value, false) {
            added += 1;
        }
        // Nothing is added after the cut, not even a line that would fit.
        assert!(!o.add(Kind::Button, b"x", b"", false));
    });
    // `text "line" "<100 bytes>"` is 114 bytes, and 115 with its line end.
    assert_eq!(added, (OUTLINE_MAX - 4) / 115);
    assert_eq!(text.len(), added * 115 + 4);
    assert!(text.len() <= OUTLINE_MAX);
    assert!(text.ends_with("\"\ncut\n"));
    assert_eq!(text.lines().count(), added + 1);
    assert!(
        text.lines().take(added).all(|l| l.len() == 114 && l.starts_with("text \"line\" \"vvv") && l.ends_with("v\""))
    );
    assert!(valid(text.as_bytes()));
}

#[test]
fn a_text_that_just_fits_has_no_cut_line_and_one_byte_more_has() {
    // One line whose whole length is `len`: `text "" "<value>"` and the line end.
    let one = |len: usize| {
        let value = vec![b'v'; len - 11];
        built(|o| {
            o.add(Kind::Text, b"", &value, false);
        })
    };
    // Room is kept for the line `cut`, so that it can always be written.
    let fits = one(OUTLINE_MAX - 4);
    assert_eq!(fits.len(), OUTLINE_MAX - 4);
    assert!(!fits.contains("cut"));
    assert_eq!(one(OUTLINE_MAX - 3), "cut\n");
    // After a line that leaves that room and no byte more, `cut` is written into it.
    let full = built(|o| {
        assert!(o.add(Kind::Text, b"", &[b'v'; OUTLINE_MAX - 15], false));
        assert!(!o.add(Kind::Button, b"x", b"", false));
    });
    assert_eq!((full.len(), full.ends_with("v\"\ncut\n")), (OUTLINE_MAX, true));
}

#[test]
fn a_line_is_measured_as_it_is_written_with_its_hex() {
    // 1,000 bytes that are each written as four: 4,000 bytes and the frame of the line.
    let value = [0xFFu8; 1000];
    let text = built(|o| {
        assert!(o.add(Kind::Text, b"", &value, false));
        assert!(!o.add(Kind::Text, b"", &[0xFF; 30], false), "30 bytes more are 120, and there is room for 81");
    });
    assert_eq!(text.len(), 4011 + 4);
    assert!(text.ends_with("\\xFF\"\ncut\n"));
}

#[test]
fn a_smaller_buffer_is_a_smaller_limit_and_is_never_overrun() {
    let mut out = [0xAAu8; 40];
    let (small, guard) = out.split_at_mut(32);
    let mut outline = Outline::new(small);
    assert!(outline.add(Kind::Button, b"Allow", b"", false)); // 18 bytes
    assert!(!outline.add(Kind::Button, b"Deny", b"", false)); // 17 more would leave no room for `cut`
    let len = outline.finish();
    assert_eq!(&small[..len], b"button \"Allow\" \"\"\ncut\n");
    assert!(guard.iter().all(|&b| b == 0xAA));
    // A buffer with no room for the line `cut` holds nothing at all.
    let mut tiny = [0u8; 3];
    let mut outline = Outline::new(&mut tiny);
    assert!(!outline.add(Kind::Button, b"", b"", false));
    assert_eq!(outline.finish(), 0);
    // A buffer above the limit is used as far as the limit.
    let mut large = vec![0u8; OUTLINE_MAX + 500];
    let mut outline = Outline::new(&mut large);
    while outline.add(Kind::Item, b"i", b"", false) {}
    assert!(outline.finish() <= OUTLINE_MAX);
}

#[test]
fn what_is_no_outline_is_told_apart() {
    let good = "heading \"Notes\" \"\"\nbutton \"Allow\" \"\" focus\n";
    assert!(valid(good.as_bytes()));
    assert!(valid(b"cut\n"));
    assert!(valid(b"item \"a\" \"b\"\ncut\n"));
    assert!(valid(b"field \"Task\" \"\" focus\n"));
    // A byte may be written in hex that need not be.
    assert!(valid(b"text \"\\x41\" \"\\x7E\\x00\"\n"));
    let bad: &[&[u8]] = &[
        b"heading \"Notes\" \"\"",     // no line end
        b"\n",                         // an empty line
        b"heading \"Notes\" \"\"\n\n", // an empty line at the end
        b"title \"Notes\" \"\"\n",     // a kind that is none
        b"Heading \"Notes\" \"\"\n",   // kinds are in small letters
        b"heading  \"Notes\" \"\"\n",  // two spaces
        b"heading \"Notes\"\n",        // no value
        b"heading \"Notes\" \"\" \n",  // a space at the end
        b"heading \"Notes\" \"\" focus \n",
        b"heading \"Notes\" \"\" focused\n",
        b"heading \"Notes\" \"\" \"more\"\n", // a third text
        b"heading \"No\"tes\" \"\"\n",        // a quote that is not written in hex
        b"heading \"No\\tes\" \"\"\n",        // a backslash that begins no hex
        b"heading \"No\\x2\" \"\"\n",         // one digit
        b"heading \"No\\x2g\" \"\"\n",        // no digit
        b"heading \"No\\xab\" \"\"\n",        // digits in small letters
        b"heading \"N\xC3\xA9\" \"\"\n",      // a byte above ASCII
        b"heading \"N\tx\" \"\"\n",           // a control byte
        b"heading \"Notes\" \"\"\r\n",        // a carriage return
        b"cut\nheading \"Notes\" \"\"\n",     // `cut` is the last line or none
        b"cut\ncut\n",
        b"cut \n",
        b"heading Notes \"\"\n", // no quotes
        b" heading \"Notes\" \"\"\n",
        b"field \"Task\" \"hunter2\"\n", // what a person typed
        b"field \"Task\" \"\\x68\"\n",
    ];
    for text in bad {
        assert!(!valid(text), "{:?}", String::from_utf8_lossy(text));
    }
    // The length: 4,096 bytes are one, a byte more is none.
    let mut long = String::from("item \"");
    long.push_str(&"p".repeat(OUTLINE_MAX - 11));
    long.push_str("\" \"\"\n");
    assert_eq!(long.len(), OUTLINE_MAX);
    assert!(valid(long.as_bytes()));
    long.insert(6, 'p');
    assert!(!valid(long.as_bytes()));
}

#[test]
fn every_outline_the_builder_makes_is_one() {
    // A fixed sequence of labels and values that covers every byte, every kind and both sizes of buffer.
    let mut seed = 0x2545_F491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let kinds = [Kind::Heading, Kind::Text, Kind::Field, Kind::Button, Kind::Item];
    for round in 0..200 {
        let mut out = [0u8; OUTLINE_MAX];
        let cap = if round % 2 == 0 { OUTLINE_MAX } else { 64 + (next() as usize % 512) };
        let mut outline = Outline::new(&mut out[..cap]);
        for _ in 0..(next() % 80) {
            let label: Vec<u8> = (0..next() % 24).map(|_| next() as u8).collect();
            let value: Vec<u8> = (0..next() % 200).map(|_| next() as u8).collect();
            outline.add(kinds[next() as usize % 5], &label, &value, next() % 4 == 0);
        }
        let len = outline.finish();
        assert!(len <= cap);
        assert!(valid(&out[..len]), "round {round}: {:?}", String::from_utf8_lossy(&out[..len]));
    }
}

#[test]
fn the_newest_outline_of_each_program_is_kept() {
    let mut memory = vec![0xAA; 3 * OUTLINE_MAX];
    let mut kept = Kept::<3>::new(&mut memory).unwrap();
    for place in 0..3 {
        assert_eq!(kept.of(place), b"", "place {place}");
    }
    kept.keep(0, b"heading \"Notes\" \"\"\n");
    kept.keep(2, b"heading \"Ticker\" \"\"\nitem \"1\" \"\"\n");
    kept.keep(2, b"heading \"Ticker\" \"\"\n");
    assert_eq!(kept.of(0), b"heading \"Notes\" \"\"\n");
    assert_eq!(kept.of(1), b"");
    assert_eq!(kept.of(2), b"heading \"Ticker\" \"\"\n");
    // A program that shows nothing says so with an empty text.
    kept.keep(0, b"");
    assert_eq!(kept.of(0), b"");
    // The program is gone, and the next in its place has shown nothing.
    kept.forget(2);
    assert_eq!(kept.of(2), b"");
}

#[test]
fn a_text_that_is_no_outline_is_dropped_and_the_one_before_stays() {
    let mut memory = vec![0; 2 * OUTLINE_MAX];
    let mut kept = Kept::<2>::new(&mut memory).unwrap();
    let good: &[u8] = b"text \"Total\" \"12\"\n";
    kept.keep(0, good);
    let mut long = vec![b'p'; OUTLINE_MAX + 1];
    long[..6].copy_from_slice(b"item \"");
    long[OUTLINE_MAX - 4..].copy_from_slice(b"\" \"\"\n");
    let bad: [&[u8]; 4] = [b"Allow me", b"field \"Task\" \"hunter2\"\n", b"text \"a\" \"b", &long];
    for text in bad {
        kept.keep(0, text);
        kept.keep(1, text);
        assert_eq!(kept.of(0), good);
        assert_eq!(kept.of(1), b"");
    }
}

#[test]
fn the_longest_outline_stays_in_the_place_of_its_program() {
    let mut memory = vec![0; 3 * OUTLINE_MAX];
    let mut kept = Kept::<3>::new(&mut memory).unwrap();
    let long = |byte: &str| format!("item \"{}\" \"\"\n", byte.repeat(OUTLINE_MAX - 11)).into_bytes();
    let all = [long("a"), long("b"), long("c")];
    for place in [1, 0, 2] {
        kept.keep(place, &all[place]);
    }
    for place in 0..3 {
        assert_eq!(all[place].len(), OUTLINE_MAX);
        assert_eq!(kept.of(place), all[place], "place {place}");
    }
}

#[test]
fn memory_with_less_than_a_place_for_each_program_keeps_nothing() {
    let mut memory = vec![0; 3 * OUTLINE_MAX];
    assert!(Kept::<3>::new(&mut memory[1..]).is_none());
    assert!(Kept::<3>::new(&mut memory).is_some());
}
