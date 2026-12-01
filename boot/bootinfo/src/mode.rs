//! The loader's choice of a graphics mode (docs/12 section 8.3), as a pure
//! function over what the firmware offers, and the boot option that asks for
//! a size.
//!
//! Tests are in `tests/mode.rs`.

use crate::{FB_FORMAT_BGRX, FB_FORMAT_RGBX};

/// A mode the firmware offers, as far as the choice needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offered {
    pub width: u32,
    pub height: u32,
    /// The pixels from the start of one scan line to the start of the next.
    pub stride_pixels: u32,
    /// `FB_FORMAT_RGBX` or `FB_FORMAT_BGRX` for a mode of 32 bits with a
    /// linear framebuffer, and `FB_FORMAT_NONE` for any other.
    pub format: u32,
}

/// The size the desktop is designed for.
pub const PREFERRED: (u32, u32) = (1280, 800);

/// The largest framebuffer of a mode the loader chooses: what a program can
/// map (docs/12 section 8.4).
pub const MODE_MAX_BYTES: u64 = 64 << 20;

/// The size the option `mode=<width>x<height>` asks for. The first word of
/// the command line that begins with `mode=` counts; when it does not name
/// two numbers above zero, in decimal, the option is as not given.
pub fn asked(cmdline: &[u8]) -> Option<(u32, u32)> {
    let mut words = cmdline.split(|&byte| byte == b' ');
    let size = words.find_map(|word| word.strip_prefix(b"mode="))?;
    let at = size.iter().position(|&byte| byte == b'x')?;
    Some((number(&size[..at])?, number(&size[at + 1..])?))
}

/// A number above zero, written in decimal digits and nothing else.
fn number(digits: &[u8]) -> Option<u32> {
    let mut value: u32 = 0;
    for &digit in digits {
        if !digit.is_ascii_digit() {
            return None;
        }
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(digit - b'0'))?;
    }
    (value != 0).then_some(value)
}

/// The pixels of a mode that can be taken: one of 32 bits with a linear
/// framebuffer, with pixels, whose scan lines hold its width, and whose
/// framebuffer a program can map.
fn pixels(mode: &Offered) -> Option<u64> {
    if mode.format != FB_FORMAT_RGBX && mode.format != FB_FORMAT_BGRX {
        return None;
    }
    if mode.width == 0 || mode.height == 0 || mode.stride_pixels < mode.width {
        return None;
    }
    let rows = u64::from(mode.stride_pixels).checked_mul(u64::from(mode.height))?;
    let bytes = rows.checked_mul(4)?;
    (bytes <= MODE_MAX_BYTES).then_some(u64::from(mode.width) * u64::from(mode.height))
}

/// The place in `modes` of the mode to take; `None` when none can be taken.
/// `current` is the place of the mode the firmware is in.
pub fn choose<I>(modes: I, current: Option<usize>, asked: Option<(u32, u32)>) -> Option<usize>
where
    I: IntoIterator<Item = Offered>,
{
    // What makes one mode better than another, the first difference
    // deciding: it is of the size asked for; it is of the size of the design;
    // it has more pixels; the firmware is in it. Of two that are alike in all
    // of this, the first in the firmware's order stays.
    let mut best: Option<(usize, (u8, u64, bool))> = None;
    for (place, mode) in modes.into_iter().enumerate() {
        let Some(pixels) = pixels(&mode) else {
            continue;
        };
        let size = (mode.width, mode.height);
        let rank = if asked == Some(size) {
            2
        } else if size == PREFERRED {
            1
        } else {
            0
        };
        let key = (rank, pixels, current == Some(place));
        if best.is_none_or(|(_, held)| key > held) {
            best = Some((place, key));
        }
    }
    best.map(|(place, _)| place)
}
