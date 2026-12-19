//! The text of a `type` call as the keys it is (docs/13 section 9.5). Each
//! character from space to `~` is its key, with Shift for a capital letter;
//! a name in braces is that key, with `Ctrl+`, `Alt+` or `Shift+` before it;
//! `{{` is a brace; a line break is `Enter` and a tab is `Tab`. A text with
//! anything else in it is no text of this form, and nothing of it is sent.

use stillkey_abi::keys::{self, ALT, CTRL, ENTER, SHIFT, TAB};

/// One key, pressed and released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    pub key: u32,
    pub mods: u32,
}

/// The modifiers a name can have before it, in small letters with their `+`.
const MODIFIERS: [(&[u8], u32); 3] = [(b"ctrl+", CTRL), (b"alt+", ALT), (b"shift+", SHIFT)];

/// A key as the keyboard sends it: a capital letter has Shift.
fn stroke(key: u32, mods: u32) -> Stroke {
    let capital = matches!(key, 0x41..=0x5A);
    Stroke { key, mods: if capital { mods | SHIFT } else { mods } }
}

/// The key that stands between two braces.
fn named(mut name: &[u8]) -> Option<Stroke> {
    let mut mods = 0;
    // A modifier is one only with something after it: `{+}` and `{Ctrl++}`
    // are the plus key.
    while let Some(&(word, bit)) =
        MODIFIERS.iter().find(|(word, _)| name.len() > word.len() && name[..word.len()].eq_ignore_ascii_case(word))
    {
        mods |= bit;
        name = &name[word.len()..];
    }
    keys::of_name(name).map(|key| stroke(key, mods))
}

/// The first key of `text` and the bytes it took. `None` when the text is
/// empty or does not begin with a key.
pub fn first(text: &[u8]) -> Option<(Stroke, usize)> {
    match *text.first()? {
        b'\n' => Some((stroke(ENTER, 0), 1)),
        b'\t' => Some((stroke(TAB, 0), 1)),
        b'{' if text.get(1) == Some(&b'{') => Some((stroke(u32::from(b'{'), 0), 2)),
        b'{' => {
            // A name ends at the first brace that closes.
            let end = text.iter().position(|&byte| byte == b'}')?;
            named(&text[1..end]).map(|stroke| (stroke, end + 1))
        }
        byte @ 0x20..=0x7E => Some((stroke(u32::from(byte), 0), 1)),
        _ => None,
    }
}

/// The keys of a text, in order.
#[derive(Clone, Debug)]
pub struct Strokes<'a> {
    text: &'a [u8],
}

impl Iterator for Strokes<'_> {
    type Item = Stroke;

    fn next(&mut self) -> Option<Stroke> {
        let (stroke, took) = first(self.text)?;
        self.text = &self.text[took..];
        Some(stroke)
    }
}

/// The keys of `text`; `None` when some part of it is no key, wherever it
/// stands.
pub fn strokes(text: &[u8]) -> Option<Strokes<'_>> {
    let mut rest = text;
    while !rest.is_empty() {
        rest = &rest[first(rest)?.1..];
    }
    Some(Strokes { text })
}
